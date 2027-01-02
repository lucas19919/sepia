//! Every Build operation is a tool through the guard, on crm and maritime. An AI drafts, and a person signed in to
//! Sepia publishes. A login never passes through a tool: `start_connect` gives a sealing link that lasts 15 minutes
//! and works once. Rosa has Build, cleared for everything. Clara is at internal, with no role, so no Build.

use crate::apps::{CRM_CUSTOMERS, World};
use crate::connect::TEST_KEY;
use crate::custom_apps::{HELPDESK, tickets};
use crate::store;
use postgres::{Client, NoTls};
use sepia_engine::{Engine, actors, build, manager};
use sepia_http::mcp;
use sepia_gateway::sealed;
use serde_json::{Value, json};

const CLIENT: &str = "Claude Code on the PC";

/// One part of a store's address, such as its host.
fn part(dsn: &str, name: &str) -> String {
    dsn.split_whitespace().find_map(|p| p.strip_prefix(&format!("{name}="))).unwrap().to_string()
}

/// A database of the test's own for a source to read, dropped when it's done.
struct Source(String);

impl Source {
    fn new(w: &World) -> Self {
        let name = format!("{}_src", w.name);
        store::admin().batch_execute(&format!("CREATE DATABASE {name}")).unwrap();
        Client::connect(&store::dsn(&name), NoTls).unwrap().batch_execute("CREATE TABLE parts (id integer PRIMARY KEY, name text); INSERT INTO parts VALUES (1, 'x');").unwrap();
        Self(name)
    }
}

impl Drop for Source {
    fn drop(&mut self) {
        store::drop(&self.0);
    }
}

/// The audit lines of one tool: who, through what, and how it went.
fn audited(w: &World, tool: &str) -> Vec<(String, Option<String>, Option<String>, String)> {
    w.client()
        .query("SELECT actor_id, through, via, outcome FROM sepia.audit WHERE tool = $1 ORDER BY id", &[&tool])
        .unwrap()
        .iter()
        .map(|r| (r.get(0), r.get(1), r.get(2), r.get(3)))
        .collect()
}

/// An AI drafts, over MCP, as the person whose token it has; only that person, signed in, publishes, and not before the
/// pack's new writes are reviewed. An agent, Ask and MCP can't publish, pin or review, and someone without Build can't
/// call a Build tool at all. Every call is on the audit log with its actor and the channel it came through.
fn an_ai_drafts_and_only_a_signed_in_person_publishes(model: &str, data: &str) {
    let mut w = World::new(model, data);
    let live = w.live_model();
    w.add_person("bot", "restricted", &live.ontology.compartments);
    w.client().execute("UPDATE sepia.actors SET kind = 'agent', role = 'model' WHERE id = 'bot'", &[]).unwrap();
    let mut e = Engine::open(&live, &w.store).unwrap();
    e.worker = Some(w.worker());
    let (rosa, clara, bot) = (w.person(&mut e, "rosa"), w.person(&mut e, "clara"), w.person(&mut e, "bot"));

    // Without Build, no Build tool; an agent has none either, even with Build in its role.
    for tool in ["build_status", "list_packs", "list_connectors", "list_changes"] {
        assert_eq!(e.call(&clara, tool, &json!({}))["error"], "not_a_model_manager", "{tool}");
        assert!(e.call(&bot, tool, &json!({})).get("error").is_some(), "an agent may not call {tool}");
    }
    assert!(audited(&w, "list_packs").iter().all(|(_, _, _, outcome)| outcome == "refused"));

    // Over MCP, the AI is Rosa's hands: it saves and installs a pack with a write to another system.
    e.set_through(Some("mcp"));
    e.client_name = Some(CLIENT.to_string());
    let status = e.call(&rosa, "build_status", &json!({}));
    assert!(status.get("error").is_none(), "{status}");
    let saved = e.call(&rosa, "save_pack", &tickets(HELPDESK));
    assert_eq!(saved["to_review"], json!(["helpdesk.open_ticket"]), "{saved}");
    assert_eq!(w.count("SELECT count(*) FROM sepia.packs WHERE id = 'tickets' AND origin = 'ai'"), 1, "a pack an AI saves says so");
    let installed = e.call(&rosa, "install_pack", &json!({ "app": "tickets" }));
    let change = installed["name"].as_str().unwrap_or_else(|| panic!("{installed}")).to_string();
    assert!(installed.get("published").is_none_or(Value::is_null), "nothing an AI does publishes: {installed}");
    // It can't publish, pin a host or review the write, not even as Rosa.
    for (tool, args) in [
        ("publish_change", json!({ "change": change })),
        ("pin_private_host", json!({ "source": "erp", "host": "10.0.0.5", "port": 5432 })),
        ("review_pack_writes", json!({ "app": "tickets", "operations": ["helpdesk.open_ticket"] })),
    ] {
        assert_eq!(e.call(&rosa, tool, &args)["error"], "signed_in_person_only", "{tool} over MCP");
    }
    let listed = e.call(&rosa, "list_changes", &json!({}));
    let waiting = listed["waiting"].as_array().unwrap().iter().find(|c| c["name"] == change.as_str()).unwrap_or_else(|| panic!("{listed}")).clone();
    assert_eq!((waiting["drafted_with"].as_str(), waiting["installs_pack"].as_str()), (Some(CLIENT), Some("tickets")), "{waiting}");
    assert_eq!(waiting["writes_to_review"], json!(["helpdesk.open_ticket"]));
    e.client_name = None;
    e.set_through(None);

    // Ask is a model working for Rosa: it can't publish either.
    let mut ask = rosa.clone();
    ask.via = Some("session:1".to_string());
    assert_eq!(e.call(&ask, "publish_change", &json!({ "change": change }))["error"], "signed_in_person_only");
    assert_eq!(e.call(&bot, "publish_change", &json!({ "change": change }))["error"], "people_only");

    // Rosa, on Sepia's screens, sees who drafted it, and publishes once she's reviewed its write.
    let read = e.call(&rosa, "change", &json!({ "name": change }));
    assert_eq!((read["started"]["with"].as_str(), read["started"]["by"].as_str()), (Some(CLIENT), Some("rosa")), "{read}");
    let approved = manager::onboarding_step(&mut e, &rosa, &w.worker(), &change, &json!({ "do": "approve" }));
    assert!(approved.get("error").is_none(), "{approved}");
    assert_eq!(e.call(&rosa, "publish_change", &json!({ "change": change }))["error"], "writes_not_reviewed");
    assert_eq!(e.call(&clara, "review_pack_writes", &json!({ "app": "tickets", "operations": ["helpdesk.open_ticket"] }))["error"], "not_a_model_manager");
    let reviewed = e.call(&rosa, "review_pack_writes", &json!({ "app": "tickets", "operations": ["helpdesk.open_ticket"] }));
    assert_eq!(reviewed["waiting"], json!([]), "{reviewed}");
    let published = e.call(&rosa, "publish_change", &json!({ "change": change }));
    assert!(published.get("error").is_none(), "the person whose AI drafted it may publish it: {published}");

    // Every call is on the log with who made it and how.
    assert_eq!(audited(&w, "install_pack"), vec![("rosa".to_string(), Some("mcp".to_string()), None, "ok".to_string())]);
    let publishes = audited(&w, "publish_change");
    assert_eq!(publishes.iter().filter(|(_, through, _, outcome)| through.as_deref() == Some("mcp") && outcome == "refused").count(), 1, "{publishes:?}");
    assert!(publishes.iter().any(|(who, _, via, outcome)| who == "rosa" && via.as_deref() == Some("session:1") && outcome == "refused"), "{publishes:?}");
    assert!(publishes.iter().any(|(who, _, _, outcome)| who == "bot" && outcome == "refused"), "{publishes:?}");
    assert_eq!(publishes.last().unwrap(), &("rosa".to_string(), None, None, "ok".to_string()));
}

#[test]
fn on_crm_an_ai_drafts_and_only_a_signed_in_person_publishes() {
    an_ai_drafts_and_only_a_signed_in_person_publishes("samples/crm", CRM_CUSTOMERS);
}

#[test]
fn on_maritime_an_ai_drafts_and_only_a_signed_in_person_publishes() {
    an_ai_drafts_and_only_a_signed_in_person_publishes("samples/maritime/model", "");
}

/// A login only ever goes through a sealing link: refused in a tool's arguments, typed on the link's page by a person
/// who may manage sources, checked, sealed, and never said back. The link names who asked through which AI, lasts 15
/// minutes and works once. Anyone else, and any AI, is told there's nothing here.
fn a_login_goes_only_through_a_sealing_link(model: &str, data: &str) {
    unsafe {
        std::env::set_var(sealed::KEY_ENV, TEST_KEY);
        // The source is a database on this machine, as the connect tests' are.
        std::env::set_var("SEPIA_ALLOW_LOCAL_SERVICES", "1");
    }
    // The worker finds its connectors from the repository, as the connect tests run it.
    std::env::set_current_dir(crate::mail::repo()).unwrap();
    let w = World::new(model, data);
    let live = w.live_model();
    let mut e = Engine::open(&live, &w.store).unwrap();
    e.worker = Some(w.worker());
    let (rosa, clara) = (w.person(&mut e, "rosa"), w.person(&mut e, "clara"));
    const WRONG: &str = "hunter2-not-the-password";

    // A tool never takes a login.
    e.set_through(Some("mcp"));
    e.client_name = Some(CLIENT.to_string());
    let refused = e.call(&rosa, "start_connect", &json!({ "system": "postgres", "source": "bt_vault", "password": WRONG }));
    assert_eq!(refused["error"], "no_logins_here", "{refused}");
    assert_eq!(e.call(&clara, "start_connect", &json!({ "system": "postgres", "source": "bt_vault" }))["error"], "not_a_model_manager");
    let asked = e.call(&rosa, "start_connect", &json!({ "system": "postgres", "source": "bt_vault" }));
    let link = asked["link"].as_str().unwrap_or_else(|| panic!("{asked}")).to_string();
    let token = link.rsplit('/').next().unwrap().to_string();
    assert!(link.contains(build::SEAL_PATH) && token.starts_with("seal_"), "{link}");
    assert_eq!((asked["minutes"].as_i64(), asked["once"].as_bool()), (Some(15), Some(true)));
    let minutes: f64 = w.client().query_one("SELECT extract(epoch FROM ends_at - made_at)::float8 / 60 FROM sepia.seal_links", &[]).unwrap().get(0);
    assert_eq!(minutes, 15.0);
    // Opening it isn't for an AI, even with Rosa's token.
    assert_eq!(build::seal_view(&mut e, &rosa, &token).0, 404);
    e.client_name = None;
    e.set_through(None);
    let mut ask = rosa.clone();
    ask.via = Some("session:1".to_string());
    assert_eq!(build::seal_view(&mut e, &ask, &token).0, 404);
    // Nor for someone who can't manage sources, who is told what a wrong link is told.
    let (status, said) = build::seal_view(&mut e, &clara, &token);
    assert_eq!((status, said["error"].as_str()), (404, Some("not_found")));
    assert_eq!(build::seal_view(&mut e, &rosa, "seal_00").1["error"], said["error"]);

    // Rosa opens it: it names who asked, through which AI, and the fields to type, never a value.
    let (status, shown) = build::seal_view(&mut e, &rosa, &token);
    assert_eq!(status, 200, "{shown}");
    assert_eq!((shown["asked_by"].as_str(), shown["asked_client"].as_str(), shown["asked_through"].as_str()), (Some("rosa"), Some(CLIENT), Some("mcp")), "{shown}");
    assert_eq!(shown["system"], "postgres");
    assert!(shown["login"]["secret"]["name"] == "password", "{shown}");

    // A wrong login fails its check, says so without the login, and leaves the link to try again.
    let src = Source::new(&w);
    let dsn = store::dsn(&src.0);
    let login = |password: &str| json!({ "login": { "host": format!("{}:{}", part(&dsn, "host"), part(&dsn, "port")), "database": src.0, "user": "sepia", "password": password } });
    let (_, failed) = build::seal(&mut e, &rosa, &token, &login(WRONG));
    assert!(failed.get("sealed").is_none() && (failed.get("error").is_some() || failed["ok"] == false), "{failed}");
    assert!(!failed.to_string().contains(WRONG), "{failed}");
    assert_eq!(build::seal_view(&mut e, &rosa, &token).0, 200, "a failed check leaves the link usable");
    // The right one is sealed, and the link is used up.
    let (status, sealed_now) = build::seal(&mut e, &rosa, &token, &login("sepia-dev"));
    assert_eq!((status, sealed_now["sealed"].as_bool()), (200, Some(true)), "{sealed_now}");
    assert!(!sealed_now.to_string().contains("sepia-dev"), "{sealed_now}");
    assert_eq!(w.count("SELECT count(*) FROM sepia.source_logins WHERE source = 'bt_vault'"), 1);
    let (status, used) = build::seal_view(&mut e, &rosa, &token);
    assert_eq!((status, used["error"].as_str()), (410, Some("used")));
    assert_eq!(build::seal(&mut e, &rosa, &token, &login("sepia-dev")).0, 410, "a link works once");

    // The AI checks it works, and is told what it may know: not the login, and not what the source holds.
    e.set_through(Some("mcp"));
    let probed = e.call(&rosa, "probe_source", &json!({ "source": "bt_vault" }));
    assert_eq!(probed["ok"], true, "{probed}");
    assert!(probed.get("names").is_none(), "{probed}");
    let status = e.call(&rosa, "build_status", &json!({}));
    assert!(status["links"].as_array().unwrap().iter().any(|l| l["source"] == "bt_vault" && l["state"] == "sealed"), "{status}");
    // It has Sepia draft the types of what was connected, once Sepia has a model for it, as a change for Rosa to publish.
    let drafting = json!({ "sources": ["bt_vault"], "goal": "See which parts run low." });
    assert_eq!(e.call(&clara, "draft_types", &drafting)["error"], "not_a_model_manager");
    assert_eq!((e.call(&rosa, "draft_types", &drafting)["error"].as_str(), status["can_draft_types"].as_bool()), (Some("no_model_to_draft_with"), Some(false)));
    w.client()
        .batch_execute(
            "INSERT INTO sepia.ai_endpoints (name, url, model, runs, highest_level) VALUES ('drafter', 'http://localhost:1/v1', 'drafting-model', 'inside', 'restricted');
             INSERT INTO sepia.ai_jobs (job, endpoint) VALUES ('modelling', 'drafter')",
        )
        .unwrap();
    assert_eq!(e.call(&rosa, "draft_types", &json!({ "sources": ["bt_nowhere"], "goal": "x" }))["error"], "no_such_source");
    e.client_name = Some(CLIENT.to_string());
    let started = e.call(&rosa, "draft_types", &drafting);
    e.client_name = None;
    let change = started["name"].as_str().unwrap_or_else(|| panic!("{started}")).to_string();
    assert!(started["open"].as_str().unwrap().ends_with(&format!("/build/changes/{change}")), "{started}");
    let listed = e.call(&rosa, "list_changes", &json!({}));
    let waiting = listed["waiting"].as_array().unwrap().iter().find(|c| c["name"] == change.as_str()).unwrap_or_else(|| panic!("{listed}"));
    assert_eq!((waiting["drafted_with"].as_str(), &waiting["open"]), (Some(CLIENT), &started["open"]), "{waiting}");
    assert_eq!(e.call(&rosa, "publish_change", &json!({ "change": change }))["error"], "signed_in_person_only");
    for _ in 0..240 {
        if w.count("SELECT count(*) FROM sepia.pipeline_runs WHERE finished_at IS NULL") == 0 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }

    // A link left 15 minutes has expired; one cancelled can't be used.
    let late = e.call(&rosa, "start_connect", &json!({ "system": "postgres", "source": "bt_late" }))["link"].as_str().unwrap().rsplit('/').next().unwrap().to_string();
    let unwanted = e.call(&rosa, "start_connect", &json!({ "system": "postgres", "source": "bt_unwanted" }))["link"].as_str().unwrap().rsplit('/').next().unwrap().to_string();
    e.set_through(None);
    w.client().execute("UPDATE sepia.seal_links SET ends_at = made_at, made_at = made_at - interval '15 minutes' WHERE source = 'bt_late'", &[]).unwrap();
    assert_eq!(build::seal_view(&mut e, &rosa, &late).1["error"], "expired");
    assert_eq!(build::seal(&mut e, &rosa, &late, &login("sepia-dev")).0, 410);
    assert_eq!(build::cancel(&mut e, &rosa, &unwanted).0, 200);
    assert_eq!(build::seal_view(&mut e, &rosa, &unwanted).1["error"], "cancelled");

    // No login reached the log, a link's token neither, and every try at a link is on it.
    for secret in [WRONG, "sepia-dev", token.as_str()] {
        assert_eq!(w.client().query_one("SELECT count(*) FROM sepia.audit WHERE args::text LIKE $1 OR coalesce(records::text, '') LIKE $1", &[&format!("%{secret}%")]).unwrap().get::<_, i64>(0), 0, "{secret} is on the log");
    }
    assert!(audited(&w, "seal_link.open").iter().any(|(who, _, _, outcome)| who == "clara" && outcome != "ok"));
    assert!(audited(&w, "seal_link.seal").iter().any(|(who, _, _, outcome)| who == "rosa" && outcome == "ok"));
    assert!(audited(&w, "start_connect").iter().all(|(_, through, _, _)| through.as_deref() == Some("mcp")));
}

#[test]
fn on_crm_a_login_goes_only_through_a_sealing_link() {
    a_login_goes_only_through_a_sealing_link("samples/crm", CRM_CUSTOMERS);
}

#[test]
fn on_maritime_a_login_goes_only_through_a_sealing_link() {
    a_login_goes_only_through_a_sealing_link("samples/maritime/model", "");
}

/// One MCP message over Streamable HTTP, answered as `/api/mcp` answers it.
fn post(e: &mut Engine<'_>, token: &str, session: Option<&str>, method: &str, params: Value) -> (u16, Option<String>, Value) {
    let answer = mcp::http::post(e, token, session, false, &json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params }).to_string());
    (answer.status, answer.session, serde_json::from_str(&answer.body).unwrap_or(Value::Null))
}

fn tool_text(reply: &Value) -> Value {
    serde_json::from_str(reply["result"]["content"][0]["text"].as_str().unwrap_or("{}")).unwrap_or(Value::Null)
}

/// `/api/mcp`: a token from Settings acts as its person, through the guard. Build's tools are listed only for someone
/// with Build, a token without Build is refused them, and the log names the token's owner. A revoked token stops.
fn mcp_over_http_acts_as_the_tokens_person(model: &str, data: &str) {
    let w = World::new(model, data);
    let live = w.live_model();
    let mut e = Engine::open(&live, &w.store).unwrap();
    e.worker = Some(w.worker());
    let (_, rosas) = actors::make_ai_token(&mut w.client(), "rosa", CLIENT).unwrap();
    let (claras_id, claras) = actors::make_ai_token(&mut w.client(), "clara", "Clara's laptop").unwrap();

    // Rosa's AI starts a session, lists Build's tools without the people-only ones, and calls one.
    let (status, session, started) = post(&mut e, &rosas, None, "initialize", json!({ "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "test", "version": "1" } }));
    assert_eq!(status, 200, "{started}");
    let session = session.expect("initialize starts a session");
    let (_, _, listed) = post(&mut e, &rosas, Some(&session), "tools/list", json!({}));
    let names: Vec<&str> = listed["result"]["tools"].as_array().unwrap().iter().filter_map(|t| t["name"].as_str()).collect();
    for tool in ["build_status", "list_packs", "save_pack", "install_pack", "edit_pack", "list_connectors", "start_connect", "probe_source", "draft_types", "list_changes"] {
        assert!(names.contains(&tool), "{tool} in {names:?}");
    }
    for tool in &build::PEOPLE_ONLY {
        assert!(!names.contains(tool), "{tool} is for a person: {names:?}");
    }
    let (_, _, called) = post(&mut e, &rosas, Some(&session), "tools/call", json!({ "name": "build_status", "arguments": {} }));
    assert!(tool_text(&called).get("error").is_none(), "{called}");
    assert_eq!(audited(&w, "build_status"), vec![("rosa".to_string(), Some("mcp".to_string()), None, "ok".to_string())]);
    // Another token can't use Rosa's session.
    assert_eq!(post(&mut e, &claras, Some(&session), "tools/list", json!({})).0, 404);

    // Clara's has no Build: none is listed, and calling one is refused, on the log as hers.
    let (_, _, listed) = post(&mut e, &claras, None, "tools/list", json!({}));
    let names: Vec<&str> = listed["result"]["tools"].as_array().unwrap().iter().filter_map(|t| t["name"].as_str()).collect();
    assert!(build::TOOLS.iter().all(|t| !names.contains(t)), "{names:?}");
    let (_, _, refused) = post(&mut e, &claras, None, "tools/call", json!({ "name": "list_packs", "arguments": {} }));
    assert_eq!(tool_text(&refused)["error"], "not_a_model_manager", "{refused}");
    assert_eq!(audited(&w, "list_packs"), vec![("clara".to_string(), Some("mcp".to_string()), None, "refused".to_string())]);

    // Revoked, the token signs in as no one.
    assert!(e.authenticate(&claras).is_ok());
    let clara = w.person(&mut e, "clara");
    let revoked = sepia_engine::ai_tokens::revoke(&mut e, &clara, claras_id);
    assert_eq!(revoked.0, 200, "{:?}", revoked.1);
    assert!(e.authenticate(&claras).is_err());
}

#[test]
fn on_crm_mcp_over_http_acts_as_the_tokens_person() {
    mcp_over_http_acts_as_the_tokens_person("samples/crm", CRM_CUSTOMERS);
}

#[test]
fn on_maritime_mcp_over_http_acts_as_the_tokens_person() {
    mcp_over_http_acts_as_the_tokens_person("samples/maritime/model", "");
}
