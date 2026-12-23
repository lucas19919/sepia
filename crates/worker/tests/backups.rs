//! Managed storage and verified backups. Garage meets `blob_store` through the Provisioner, against a
//! fake of its admin API. Backups go out encrypted to every destination and the newest is restored into a scratch
//! database and checked; a check that fails waits in Decisions. Everything is for whoever may manage sources, set up and
//! run by a person on Sepia's screens, never an agent or an AI, and no login, key or password reaches an answer, an
//! error, the audit log or a destination unencrypted.
//!
//! The programs a backup runs (pg_dump, age, restic) are `backups::tools::Fake` here, which keeps destinations in
//! memory and dumps every table's rows as the store counts them, so the restore into a scratch database and its count
//! are Sepia's own. Each runs on crm and on maritime. Rosa manages Sepia and has Build; Clara has neither. Needs the
//! containers from `docker compose up` in `deploy/`.

use crate::apps::{CRM_CUSTOMERS, World};
use crate::connect::TEST_KEY;
use sepia_engine::backups::{self, tools};
use sepia_engine::{Engine, managed};
use sepia_gateway::sealed;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::{LazyLock, Mutex, OnceLock};

/// A recipient from age's own documentation: the recovery key's public half, as a person's browser gives it.
pub(crate) const RECIPIENT: &str = "age1ql3z7hjy54pw3hyww5ayyfg7zqgvc7w3j2elw8zmrj2kg5sfn9aqmcac8p";
pub(crate) const NAS_PASSWORD: &str = "hunter2-nas-secret";
const HOST_KEY: &str = "SHA256:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";

pub(crate) static FAKE: LazyLock<tools::Fake> = LazyLock::new(tools::Fake::default);

pub(crate) fn setup() {
    unsafe {
        std::env::set_var(sealed::KEY_ENV, TEST_KEY);
    }
    let _ = tools::OVERRIDE.set(&*FAKE);
}

/// Everything a test's answers said, to look for a secret in.
fn all_said(answers: &[&Value]) -> String {
    answers.iter().map(|a| a.to_string()).collect::<Vec<_>>().join("\n")
}

fn audit_text(w: &World) -> String {
    w.client().query("SELECT tool || ' ' || args::text || ' ' || outcome FROM sepia.audit ORDER BY id", &[]).unwrap().iter().map(|r| r.get::<_, String>(0)).collect::<Vec<_>>().join("\n")
}

/// A NAS's login, with a folder of the test's own, as the fake destinations are shared by every test.
pub(crate) fn nas(host: &str, folder: &str) -> Value {
    json!({ "host": host, "prefix": format!("/volume1/{folder}"), "user": "sepia", "password": NAS_PASSWORD, "host_key": HOST_KEY })
}

/// Someone without Build sees no Backups and changes nothing; Backups' tab is on the rail only of whoever may manage
/// sources; an agent and an AI over MCP or a token can't set up, run, check or change backups, or turn storage on.
fn only_a_signed_in_admin_has_backups(model: &str, data: &str) {
    setup();
    let mut w = World::new(model, data);
    w.change(json!({ "install_app": "backups" }));
    let live = w.live_model();
    w.add_person("bot", "restricted", &live.ontology.compartments);
    w.client().execute("UPDATE sepia.actors SET kind = 'agent', role = 'model' WHERE id = 'bot'", &[]).unwrap();
    let mut e = Engine::open(&live, &w.store).unwrap();
    e.worker = Some(w.worker());
    let (rosa, clara, bot) = (w.person(&mut e, "rosa"), w.person(&mut e, "clara"), w.person(&mut e, "bot"));

    // The app is on Rosa's rail with its own view, and not on Clara's at all.
    let apps = e.call(&rosa, "apps", &json!({}));
    let mine = apps["apps"].as_array().unwrap_or_else(|| panic!("{apps}")).iter().find(|a| a["app"] == "backups").unwrap_or_else(|| panic!("no Backups for Rosa: {apps}")).clone();
    assert_eq!(mine["entries"][0]["view"], "backups", "{mine}");
    let theirs = e.call(&clara, "apps", &json!({}));
    assert!(!theirs.to_string().contains("\"backups\""), "Clara sees Backups: {theirs}");

    // Clara is told there's nothing here, and every change is refused and logged.
    assert_eq!(backups::overview(&mut e, &clara)["error"], "not_found");
    for answer in [
        backups::set_key(&mut e, &clara, &json!({ "recipient": RECIPIENT })),
        backups::set(&mut e, &clara, &json!({ "daily": 30 })),
        backups::destinations(&mut e, &clara, &json!({ "do": "check", "kind": "sftp", "login": nas("100.101.7.12", "clara") })),
        backups::run_now(&mut e, &clara, &json!({ "do": "backup" })),
        managed::turn_on(&mut e, &clara, "garage", &json!({ "name": "files" })),
    ] {
        assert!(answer.get("error").is_some(), "Clara changed backups: {answer}");
    }
    assert_eq!(e.call(&clara, "backup_status", &json!({}))["error"], "not_a_model_manager");
    assert!(backups::settings(&mut w.client()).recipient.is_none());

    // An agent can't, even with Build in its role and cleared for everything.
    for tool in ["backup_status", "back_up_now", "set_backup_retention", "turn_on_storage", "check_restore"] {
        assert!(e.call(&bot, tool, &json!({})).get("error").is_some(), "an agent may call {tool}");
    }
    assert!(backups::set(&mut e, &bot, &json!({ "daily": 30 })).get("error").is_some());

    // Over MCP, Rosa's AI may look and ask for a sealing link, never provision, back up, check or change what's kept.
    e.set_through(Some("mcp"));
    assert!(e.call(&rosa, "backup_status", &json!({})).get("error").is_none());
    for (tool, args) in [("turn_on_storage", json!({ "gigabytes": 100 })), ("back_up_now", json!({})), ("check_restore", json!({})), ("set_backup_retention", json!({ "daily": 30 }))] {
        assert_eq!(e.call(&rosa, tool, &args)["error"], "signed_in_person_only", "{tool}");
    }
    for answer in [
        managed::turn_on(&mut e, &rosa, "garage", &json!({ "name": "files" })),
        backups::set(&mut e, &rosa, &json!({ "daily": 30 })),
        backups::set_key(&mut e, &rosa, &json!({ "recipient": RECIPIENT })),
        backups::run_now(&mut e, &rosa, &json!({ "do": "check" })),
    ] {
        assert_eq!(answer["error"], "signed_in_person_only", "{answer}");
    }
    let link = e.call(&rosa, "add_backup_destination", &json!({ "kind": "sftp" }));
    assert!(link["link"].as_str().is_some_and(|l| l.contains("/build/data/seal/seal_")), "{link}");
    // The tools an AI is shown leave out what's only a person's.
    let shown: Vec<String> = sepia_engine::build::definitions().iter().filter_map(|d| d["name"].as_str().map(str::to_string)).collect();
    assert!(shown.contains(&"backup_status".to_string()) && !shown.contains(&"back_up_now".to_string()) && !shown.contains(&"turn_on_storage".to_string()));
    e.set_through(Some("api"));
    assert_eq!(backups::set(&mut e, &rosa, &json!({ "daily": 30 }))["error"], "signed_in_person_only");
    e.set_through(None);
    assert_eq!(backups::settings(&mut w.client()).daily, 14, "what's kept changed");

    // Each refusal is on the record.
    let audited = audit_text(&w);
    assert!(audited.contains("backups.settings") && audited.contains("refused"), "{audited}");
}

#[test]
fn on_crm_only_a_signed_in_admin_has_backups() {
    only_a_signed_in_admin_has_backups("samples/crm", CRM_CUSTOMERS);
}

#[test]
fn on_maritime_only_a_signed_in_admin_has_backups() {
    only_a_signed_in_admin_has_backups("samples/maritime/model", "");
}

/// A backup goes out to its destination, the newest keeps the only key that opens it, and its restore checks out row
/// for row in a scratch database. A NAS on a private network is refused in production until its host is pinned. When a
/// restore doesn't match, the check waits in Decisions for Rosa, not Clara, until she dismisses it. No password, key or
/// login is anywhere it shouldn't be.
fn a_backup_goes_out_and_a_failed_check_waits_in_decisions(model: &str, data: &str) {
    setup();
    let w = World::new(model, data);
    let live = w.live_model();
    let mut e = Engine::open(&live, &w.store).unwrap();
    e.worker = Some(w.worker());
    let (rosa, clara) = (w.person(&mut e, "rosa"), w.person(&mut e, "clara"));
    let mut said: Vec<Value> = Vec::new();

    // The recovery key: only the public half is taken.
    let private = backups::set_key(&mut e, &rosa, &json!({ "recipient": "AGE-SECRET-KEY-1QQQQ" }));
    assert_eq!(private["error"], "private_half", "{private}");
    assert_eq!(backups::set_key(&mut e, &rosa, &json!({ "recipient": "age1nope" }))["error"], "bad_recipient");
    assert_eq!(backups::set_key(&mut e, &rosa, &json!({ "recipient": RECIPIENT }))["ok"], true);
    // Nothing starts before there's somewhere to go.
    assert_eq!(backups::set(&mut e, &rosa, &json!({ "start": true }))["error"], "no_destination");

    // A NAS whose folder is read-only fails at writing, with its fix, and nothing is sealed.
    let readonly = backups::destinations(&mut e, &rosa, &json!({ "do": "check", "kind": "sftp", "label": "NAS", "login": nas("readonly.nas.test", &w.name) }));
    assert_eq!(readonly["ok"], false, "{readonly}");
    let failed: Vec<&Value> = readonly["steps"].as_array().unwrap().iter().filter(|s| s["ok"] == false).collect();
    assert_eq!(failed.len(), 1);
    assert_eq!(failed[0]["step"], "write");
    assert!(failed[0]["fix"].as_str().is_some_and(|f| f.contains("write access")), "{readonly}");
    said.push(readonly);

    // The NAS on Tailscale, checked step by step and sealed.
    let checked = backups::destinations(&mut e, &rosa, &json!({ "do": "check", "kind": "sftp", "label": "Synology NAS, office", "login": nas("100.101.7.12", &w.name) }));
    assert_eq!(checked["ok"], true, "{checked}");
    assert_eq!(checked["steps"].as_array().unwrap().len(), 5);
    let source = checked["source"].as_str().unwrap().to_string();
    said.push(checked.clone());

    // In production, the unpinned private host is refused, and once pinned for this source, it's reached.
    let dest = backups::dest::Dest::compose("sftp", &nas("100.101.7.12", &w.name)).ok().unwrap();
    let refusal = backups::refused_in(&mut w.client(), &source, &dest, true).expect("an unpinned private destination was let through in production");
    assert_eq!(refusal.code, "private_not_pinned");
    assert!(!refusal.message.contains(NAS_PASSWORD) && !refusal.fix.contains(NAS_PASSWORD));
    assert!(backups::refused_in(&mut w.client(), "another_source", &dest, true).is_some());
    let pinned = sepia_engine::peers::pin(&mut e, &rosa, &json!({ "name": source, "host": "100.101.7.12", "port": 22 }));
    assert_eq!(pinned["ok"], true, "{pinned}");
    assert!(backups::refused_in(&mut w.client(), &source, &dest, true).is_none());
    assert!(backups::refused_in(&mut w.client(), "another_source", &dest, true).is_some(), "a pin works for another source");

    assert_eq!(backups::destinations(&mut e, &rosa, &json!({ "do": "add", "source": source }))["ok"], true);
    let started = backups::set(&mut e, &rosa, &json!({ "start": true }));
    assert_eq!(started["started"], true, "{started}");
    assert_eq!(started["keep"], json!({ "daily": 14, "weekly": 8, "monthly": 12 }));

    // A backup now, and its restore checked: every table's rows match.
    let made = backups::run_now(&mut e, &rosa, &json!({ "do": "backup", "wait": true }));
    assert_eq!(made["ok"], true, "{made}");
    let first = backups::overview(&mut e, &rosa);
    assert_eq!(first["backups"][0]["state"], "done", "{first}");
    assert_eq!((first["backups"][0]["sent_to"].as_i64(), first["backups"][0]["sent_of"].as_i64()), (Some(1), Some(1)), "{first}");
    assert_eq!(FAKE.snapshots(&dest), 1);
    let check = backups::run_now(&mut e, &rosa, &json!({ "do": "check", "wait": true }));
    let check_id = check["id"].as_i64().unwrap_or_else(|| panic!("{check}"));
    let view = backups::check_view(&mut e, &rosa, check_id);
    assert_eq!(view["ok"], true, "{view}");
    assert!(view["tables"].as_i64().unwrap() > 10 && view["tables"] == view["matched"], "{view}");
    assert_eq!(e.call(&rosa, "decisions", &json!({}))["kinds"]["backup"], 0);
    said.extend([first, view]);

    // A backup taken while the audit log was written comes back 12 rows short, which the check catches.
    let db = w.name.clone();
    FAKE.short.lock().unwrap().insert(db, ("sepia.audit".to_string(), 12));
    assert_eq!(backups::run_now(&mut e, &rosa, &json!({ "do": "backup", "wait": true }))["ok"], true);
    // Only the newest backup keeps the key that opens it.
    assert_eq!(w.count("SELECT count(*) FROM sepia.backups WHERE check_sealed IS NOT NULL"), 1);
    let bad = backups::run_now(&mut e, &rosa, &json!({ "do": "check", "wait": true }));
    let bad_id = bad["id"].as_i64().unwrap();
    let bad_view = backups::check_view(&mut e, &rosa, bad_id);
    assert_eq!(bad_view["ok"], false, "{bad_view}");
    assert_eq!(bad_view["mismatched"][0]["table"], "sepia.audit", "{bad_view}");
    assert_eq!(bad_view["matched"].as_i64().unwrap() + 1, bad_view["tables"].as_i64().unwrap());

    // It waits in Rosa's Decisions, and Clara sees no trace of it.
    let decisions = e.call(&rosa, "decisions", &json!({ "kind": "backup" }));
    assert_eq!(decisions["kinds"]["backup"], 1, "{decisions}");
    assert_eq!(decisions["choices"][0]["opens"]["backup_check"], bad_id, "{decisions}");
    let hers = e.call(&clara, "decisions", &json!({}));
    assert_eq!(hers["kinds"]["backup"], 0, "{hers}");
    assert_eq!(backups::check_view(&mut e, &clara, bad_id)["error"], "not_found");
    assert!(backups::dismiss(&mut e, &clara, bad_id).get("error").is_some());
    assert_eq!(backups::dismiss(&mut e, &rosa, bad_id)["ok"], true);
    assert_eq!(e.call(&rosa, "decisions", &json!({}))["kinds"]["backup"], 0);
    said.extend([decisions, bad_view]);

    // The scratch database is gone again.
    assert_eq!(w.count(&format!("SELECT count(*) FROM pg_database WHERE datname = '{}_check'", w.name)), 0);

    // No password, key or login anywhere: not in an answer, an error or the audit log, and the destination holds only
    // what was encrypted, never the NAS's password.
    let answers: Vec<&Value> = said.iter().collect();
    let text = format!("{}\n{}", all_said(&answers), audit_text(&w));
    for secret in [NAS_PASSWORD, "AGE-SECRET-KEY-FAKE", TEST_KEY] {
        assert!(!text.contains(secret), "{secret} reached an answer or the audit log");
    }
    assert!(!String::from_utf8_lossy(&FAKE.everything()).contains(NAS_PASSWORD), "the NAS's password went to the NAS's files");
    let sealed_text: String = w.client().query_one("SELECT encode(sealed, 'escape') FROM sepia.source_logins WHERE source = $1", &[&source]).unwrap().get(0);
    assert!(!sealed_text.contains(NAS_PASSWORD), "the login isn't sealed");
}

#[test]
fn on_crm_a_backup_goes_out_and_a_failed_check_waits_in_decisions() {
    a_backup_goes_out_and_a_failed_check_waits_in_decisions("samples/crm", CRM_CUSTOMERS);
}

#[test]
fn on_maritime_a_backup_goes_out_and_a_failed_check_waits_in_decisions() {
    a_backup_goes_out_and_a_failed_check_waits_in_decisions("samples/maritime/model", "");
}

// --- Garage, against a fake of its admin API --------------------------------------------------------------------------

/// What one store's Garage holds: its node's role, its buckets and keys, and every call, by the admin key it was made
/// for, so two tests' stores are two Garages.
#[derive(Default)]
pub(crate) struct Garage {
    roles: Vec<Value>,
    layout_version: u64,
    buckets: BTreeMap<String, Value>,
    keys: BTreeMap<String, String>,
    allowed: Vec<(String, String)>,
    pub(crate) calls: Vec<String>,
}

pub(crate) static GARAGES: LazyLock<Mutex<BTreeMap<String, Garage>>> = LazyLock::new(|| Mutex::new(BTreeMap::new()));
static SERVER: OnceLock<String> = OnceLock::new();
/// `SEPIA_MANAGED_DIR` is one for the whole process, so the samples' Garage tests take turns with it.
pub(crate) static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

pub(crate) fn fake_garage() -> String {
    SERVER
        .get_or_init(|| {
            let server: &'static tiny_http::Server = Box::leak(Box::new(tiny_http::Server::http("127.0.0.1:0").unwrap()));
            let port = server.server_addr().to_ip().unwrap().port();
            std::thread::spawn(move || {
                for mut request in server.incoming_requests() {
                    let auth = request.headers().iter().find(|h| h.field.equiv("Authorization")).map(|h| h.value.to_string()).unwrap_or_default();
                    let token = auth.strip_prefix("Bearer ").unwrap_or_default().to_string();
                    let mut body = String::new();
                    let _ = request.as_reader().read_to_string(&mut body);
                    let body: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
                    let (method, url) = (request.method().to_string(), request.url().to_string());
                    let mut garages = GARAGES.lock().unwrap();
                    let (status, answer) = match garages.get_mut(&token) {
                        None => (403, json!({ "message": "Forbidden" })),
                        Some(g) => {
                            g.calls.push(format!("{method} {url}"));
                            answer(g, &method, &url, &body)
                        }
                    };
                    drop(garages);
                    let _ = request.respond(tiny_http::Response::from_string(answer.to_string()).with_status_code(status));
                }
            });
            format!("http://127.0.0.1:{port}")
        })
        .clone()
}

fn answer(g: &mut Garage, method: &str, url: &str, body: &Value) -> (u16, Value) {
    let query = |name: &str| url.split_once('?').and_then(|(_, q)| q.split('&').find_map(|p| p.strip_prefix(&format!("{name}=")))).map(str::to_string);
    let path = url.split('?').next().unwrap_or_default();
    match (method, path) {
        ("GET", "/v1/health") => (200, json!({ "status": "healthy" })),
        ("GET", "/v1/status") => (200, json!({ "node": "node1", "layout": { "version": g.layout_version, "roles": g.roles } })),
        ("POST", "/v1/layout") => {
            g.roles = body.as_array().cloned().unwrap_or_default();
            (200, json!({}))
        }
        ("POST", "/v1/layout/apply") => {
            g.layout_version = body["version"].as_u64().unwrap_or(0);
            (200, json!({}))
        }
        ("GET", "/v1/bucket") => {
            let found = query("globalAlias").and_then(|a| g.buckets.values().find(|b| b["globalAliases"][0] == a.as_str()).cloned()).or_else(|| query("id").and_then(|id| g.buckets.get(&id).cloned()));
            match found {
                Some(b) => (200, b),
                None => (404, json!({ "message": "no such bucket" })),
            }
        }
        ("POST", "/v1/bucket") => {
            let id = format!("b{}", g.buckets.len() + 1);
            let b = json!({ "id": id, "globalAliases": [body["globalAlias"]], "bytes": 1234, "objects": 2, "quotas": { "maxSize": null } });
            g.buckets.insert(id, b.clone());
            (200, b)
        }
        ("PUT", "/v1/bucket") => {
            let id = query("id").unwrap_or_default();
            match g.buckets.get_mut(&id) {
                Some(b) => {
                    b["quotas"] = body["quotas"].clone();
                    (200, b.clone())
                }
                None => (404, json!({})),
            }
        }
        ("POST", "/v1/key") => {
            let id = format!("GK{}", g.keys.len() + 1);
            let secret = format!("garage-secret-{}-do-not-show", g.keys.len() + 1);
            g.keys.insert(id.clone(), secret.clone());
            (200, json!({ "accessKeyId": id, "secretAccessKey": secret, "name": body["name"] }))
        }
        ("DELETE", "/v1/key") => {
            let id = query("id").unwrap_or_default();
            g.keys.remove(&id);
            (200, json!({}))
        }
        ("POST", "/v1/bucket/allow") => {
            g.allowed.push((body["bucketId"].as_str().unwrap_or_default().to_string(), body["accessKeyId"].as_str().unwrap_or_default().to_string()));
            (200, json!({}))
        }
        ("POST", "/v1/bucket/deny") => {
            let pair = (body["bucketId"].as_str().unwrap_or_default().to_string(), body["accessKeyId"].as_str().unwrap_or_default().to_string());
            g.allowed.retain(|p| *p != pair);
            (200, json!({}))
        }
        _ => (404, json!({ "message": "no such route" })),
    }
}

/// Rosa turns on file storage on this server: Garage's node gets its role and space, a bucket and a key that may use
/// only it, which is sealed as Drive's file store's login, with Garage's host pinned for it. Turning it off takes the
/// key's rights away and keeps every file; on again gives them back; removing deletes the key. Its key files are
/// written for Garage to read. Nothing secret is said or logged, and an AI can't do any of it.
fn garage_meets_blob_store_through_the_provisioner(model: &str, data: &str) {
    setup();
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let url = fake_garage();
    unsafe {
        std::env::set_var("SEPIA_MANAGED_GARAGE_URL", &url);
    }
    let w = World::new(model, data);
    let live = w.live_model();
    let mut e = Engine::open(&live, &w.store).unwrap();
    e.worker = Some(w.worker());
    let (rosa, clara) = (w.person(&mut e, "rosa"), w.person(&mut e, "clara"));
    // This store's Garage, with the admin key Sepia made and sealed for it.
    let (_, admin) = managed::admin(&mut e, "garage").unwrap();
    let token = admin.secret("admin_token").unwrap().expose().to_string();
    assert_eq!(token.len(), 64);
    GARAGES.lock().unwrap().insert(token.clone(), Garage::default());
    let garage = |f: &dyn Fn(&Garage)| f(GARAGES.lock().unwrap().get(&token).unwrap());

    // Its key files, for Garage to read as it starts.
    let dir = std::env::temp_dir().join(format!("{}-managed", w.name));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("garage")).unwrap();
    unsafe {
        std::env::set_var(managed::DIR_ENV, &dir);
    }
    assert!(managed::write_key_files(&mut w.client()).is_empty());
    assert_eq!(std::fs::read_to_string(dir.join("garage/admin_token")).unwrap(), token);
    assert_eq!(std::fs::read_to_string(dir.join("garage/rpc_secret")).unwrap().len(), 64);

    // Not for Clara, nor for Rosa's AI.
    assert_eq!(managed::turn_on(&mut e, &clara, "garage", &json!({ "name": "files" }))["error"], "not_a_data_manager");
    assert_eq!(managed::overview(&mut e, &clara)["error"], "not_a_data_manager");
    e.set_through(Some("mcp"));
    assert_eq!(managed::turn_on(&mut e, &rosa, "garage", &json!({ "name": "files" }))["error"], "signed_in_person_only");
    assert_eq!(e.call(&rosa, "turn_on_storage", &json!({ "gigabytes": 200 }))["error"], "signed_in_person_only");
    e.set_through(None);
    garage(&|g| assert!(g.calls.is_empty(), "an AI reached Garage: {:?}", g.calls));

    // Rosa turns it on with 200 GB.
    let on = managed::turn_on(&mut e, &rosa, "garage", &json!({ "name": "files", "capability": "blob_store", "settings": { "gigabytes": 200 } }));
    assert_eq!(on["ok"], true, "{on}");
    assert_eq!((on["resource"]["state"].as_str(), on["resource"]["source"].as_str()), (Some("running"), Some("lake")), "{on}");
    garage(&|g| {
        assert_eq!(g.roles[0]["capacity"], 200_000_000_000u64);
        assert_eq!(g.layout_version, 1);
        let bucket = g.buckets.values().next().unwrap();
        assert_eq!(bucket["globalAliases"][0], "sepia-files");
        assert_eq!(bucket["quotas"]["maxSize"], 200_000_000_000u64);
        assert_eq!(g.allowed.len(), 1);
    });
    let (connector, how): (String, String) = w.client().query_one("SELECT connector, how FROM sepia.source_logins WHERE source = 'lake'", &[]).map(|r| (r.get(0), r.get(1))).unwrap();
    assert_eq!((connector.as_str(), how.as_str()), ("lake", "managed"));
    assert_eq!(sepia_engine::peers::line(&mut w.client(), "lake"), json!("garage:3900"));

    // Turning it on again finds it there.
    assert_eq!(managed::turn_on(&mut e, &rosa, "garage", &json!({ "name": "files" }))["already"], true);
    let shown = managed::overview(&mut e, &rosa);
    let resource = &shown["services"][0]["resources"][0];
    assert_eq!((resource["healthy"].as_bool(), resource["now"]["used"].as_i64()), (Some(true), Some(1234)), "{shown}");

    // Backups may use a bucket of its own on it.
    let here = backups::destinations(&mut e, &rosa, &json!({ "do": "here" }));
    assert_eq!(here["ok"], true, "{here}");
    garage(&|g| assert!(g.buckets.values().any(|b| b["globalAliases"][0] == "sepia-backups")));

    // Off keeps the files and takes the key's rights away; on again gives them back; removed deletes the key.
    let off = managed::change(&mut e, &rosa, "garage", &json!({ "name": "files", "do": "suspend" }));
    assert_eq!(off["resource"]["state"], "suspended", "{off}");
    garage(&|g| assert_eq!(g.allowed.len(), 1, "only Backups' key is allowed now"));
    assert_eq!(managed::turn_on(&mut e, &rosa, "garage", &json!({ "name": "files" }))["resource"]["state"], "running");
    garage(&|g| assert_eq!(g.allowed.len(), 2));
    let gone = managed::change(&mut e, &rosa, "garage", &json!({ "name": "files", "do": "remove" }));
    assert_eq!(gone["resource"]["state"], "removed", "{gone}");
    garage(&|g| {
        assert_eq!(g.keys.len(), 1, "the files' key is still there");
        assert_eq!(g.buckets.len(), 2, "a bucket went with its key");
    });

    // Nothing secret said or logged: not Garage's admin key, nor a key it made.
    let text = format!("{}\n{}\n{}\n{}", all_said(&[&on, &shown, &off, &gone, &here]), audit_text(&w), on["resource"]["details"], shown);
    for secret in [token.as_str(), "garage-secret-", "rpc_secret\":"] {
        assert!(!text.contains(secret), "{secret} was said or logged");
    }
    let audited = audit_text(&w);
    assert!(audited.contains("managed.provision") && audited.contains("managed.suspend") && audited.contains("managed.remove"), "{audited}");
}

#[test]
fn on_crm_garage_meets_blob_store_through_the_provisioner() {
    garage_meets_blob_store_through_the_provisioner("samples/crm", CRM_CUSTOMERS);
}

#[test]
fn on_maritime_garage_meets_blob_store_through_the_provisioner() {
    garage_meets_blob_store_through_the_provisioner("samples/maritime/model", "");
}
