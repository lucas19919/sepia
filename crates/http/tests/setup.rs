//! The guided first-run setup: only a new, empty install has one, only its first admin sees or
//! completes it, and its invite links work once and are in no record. Against real Postgres, over HTTP as the browser
//! uses it. Needs `docker compose up` in `deploy/`.

use crate::store;
use postgres::{Client, NoTls};
use sepia_engine::first_run;
use sepia_engine::live::Live;
use sepia_engine::{Engine, actors};
use sepia_http::http;
use sepia_ontology::Compiled;
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::net::TcpStream;

/// A model that already has a type, as the samples and today's installs do.
pub const WITH_TYPES: &str = r#"
language: "0.1"
levels: [public, internal, confidential, restricted]
object_types:
  Invoice:
    meaning: "A bill we sent."
    title: number
    properties:
      number: { type: string, required: true, meaning: "Its number." }
    security:
      read: { level: internal }
"#;

const PASSWORD: &str = "a-long-first-password";
const FROM_SEPIA: &str = "Content-Type: application/json\r\nX-Sepia: 1\r\n";

/// A workspace served over HTTP, from an empty model or one with types, with the code its server printed.
pub struct Served {
    dir: std::path::PathBuf,
    compiled: &'static Compiled,
    name: String,
    dsn: String,
    code: String,
    pub port: u16,
}

impl Served {
    pub fn start(model: Option<&str>) -> Self {
        let (name, dsn) = store::empty("setup");
        let dir = std::env::temp_dir().join(format!("{name}-model"));
        let _ = std::fs::remove_dir_all(&dir);
        match model {
            None => assert!(sepia_engine::live::start_empty(&dir).unwrap()),
            Some(text) => {
                std::fs::create_dir_all(&dir).unwrap();
                std::fs::write(dir.join("ontology.yaml"), text).unwrap();
            }
        }
        let compiled: &'static Compiled = Box::leak(Box::new(sepia_engine::live::load(&dir).unwrap()));
        let code = first_run::new_code(&mut Engine::open(compiled, &dsn).unwrap()).unwrap().expect("a new install has no admin, so it gets a code");
        let live: &'static Live = Box::leak(Box::new(Live::new(Some(dir.clone()), sepia_engine::live::load(&dir).unwrap())));
        let server: &'static sepia_http::http::HttpServer = Box::leak(Box::new(sepia_http::http::HttpServer::bind("127.0.0.1:0").unwrap()));
        let port = server.server_addr().port();
        let served = dsn.clone();
        std::thread::spawn(move || http::serve(server, live, &served, 2, &http::App { dir: None, secure_cookie: false, worker: None, forwarded_for: false }));
        Self { dir, compiled, name, dsn, code, port }
    }

    pub fn client(&self) -> Client {
        Client::connect(&self.dsn, NoTls).unwrap()
    }

    pub fn get(&self, path: &str, who: &str) -> (u16, Value) {
        let (status, _, body) = request(self.port, "GET", path, who, "");
        (status, serde_json::from_str(&body).unwrap_or(Value::Null))
    }

    pub fn post(&self, path: &str, who: &str, body: Value) -> (u16, Value) {
        let (status, _, body) = request(self.port, "POST", path, &format!("{FROM_SEPIA}{who}"), &body.to_string());
        (status, serde_json::from_str(&body).unwrap_or(Value::Null))
    }

    /// Makes the first admin with the code, as the setup's first step does, and gives their cookie.
    pub fn first_admin(&self, name: &str) -> String {
        let made = json!({ "code": first_run::shown(&self.code), "name": name, "password": PASSWORD }).to_string();
        let (status, head, body) = request(self.port, "POST", "/api/first-run", FROM_SEPIA, &made);
        assert_eq!(status, 200, "{body}");
        login_from(&head)
    }

    /// Adds a person with a password and signs them in.
    pub fn person(&self, name: &str, level: &str, compartments: &[String]) -> String {
        actors::add(&mut self.client(), &self.compiled.ontology, name, "person", level, compartments, None).unwrap();
        actors::set_password(&mut self.client(), name, PASSWORD).unwrap();
        let (status, head, body) = request(self.port, "POST", "/api/sign-in", FROM_SEPIA, &json!({ "name": name, "password": PASSWORD }).to_string());
        assert_eq!(status, 200, "{body}");
        login_from(&head)
    }

    pub fn audit(&self) -> String {
        self.client().query("SELECT tool || ' ' || args::text || ' ' || outcome FROM sepia.audit ORDER BY id", &[]).unwrap().iter().map(|r| r.get::<_, String>(0)).collect::<Vec<_>>().join("\n")
    }
}

impl Drop for Served {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
        store::drop(&self.name);
    }
}

pub fn request(port: u16, method: &str, path: &str, headers: &str, body: &str) -> (u16, String, String) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream.set_read_timeout(Some(std::time::Duration::from_secs(60))).unwrap();
    write!(stream, "{method} {path} HTTP/1.0\r\n{headers}Content-Length: {}\r\n\r\n{body}", body.len()).unwrap();
    let mut reply = String::new();
    stream.read_to_string(&mut reply).unwrap();
    let status = reply.split_whitespace().nth(1).and_then(|s| s.parse().ok()).unwrap_or(0);
    let (head, rest) = reply.split_once("\r\n\r\n").unwrap_or((&reply, ""));
    (status, head.to_string(), rest.to_string())
}

fn login_from(head: &str) -> String {
    let line = head.lines().find(|l| l.to_lowercase().starts_with("set-cookie: sepia_login=")).unwrap_or_else(|| panic!("no login cookie in {head}"));
    format!("Cookie: {}\r\n", line["set-cookie: ".len()..].split(';').next().unwrap())
}

#[test]
fn guard_setup_never_shows_on_an_install_that_already_has_types() {
    let w = Served::start(Some(WITH_TYPES));
    // The first admin is still made with the code, on its own screen, not in the setup's frame.
    assert_eq!(w.get("/api/first-run", ""), (200, json!({ "first_admin": true, "setup": false })));
    let admin = w.first_admin("rosa");
    // No setup was begun, so nobody is ever told of one, and asking for it finds none.
    assert_eq!(w.client().query_opt("SELECT 1 FROM sepia.settings WHERE key = 'setup'", &[]).unwrap().map(|_| ()), None);
    let (status, me) = w.get("/api/me", &admin);
    assert_eq!(status, 200, "{me}");
    assert_eq!(me["setup"], Value::Null, "{me}");
    // Nothing was synced yet, so Sepia opens without a type, for Build to say what to do, and a read says why it can't.
    assert_eq!(me["catalog"], json!({ "types": [] }), "{me}");
    let (_, refused) = w.post("/tools/query", &admin, json!({ "type": "Invoice" }));
    assert_eq!(refused["error"], "model_mismatch", "{refused}");
    assert!(refused["message"].as_str().unwrap().starts_with("Nothing has been loaded"), "{refused}");
    // Where the first sync is started from answers already, for whoever looks after the data and nobody else.
    let (status, sources) = w.post("/tools/sources", &admin, json!({}));
    assert_eq!((status, sources["sources"].clone()), (200, json!([])), "{sources}");
    let ida = w.person("ida", "internal", &[]);
    assert_eq!(w.post("/tools/sources", &ida, json!({})).1["error"], "not_a_data_manager");
    assert_eq!(w.get("/api/me", &ida).1["catalog"], json!({ "types": [] }));
    assert_eq!(w.get("/api/setup", &admin).0, 404);
    for what in ["workspace", "skip", "apps", "invite", "dismiss"] {
        let (status, refused) = w.post("/api/setup", &admin, json!({ "do": what, "people": [{ "email": "ida@firm.example", "level": "admin" }] }));
        assert_eq!((status, refused["error"].as_str()), (404, Some("no_setup")), "{what}: {refused}");
    }
    // Nothing was made or changed by those.
    assert_eq!(w.client().query_one("SELECT count(*) FROM sepia.actors", &[]).unwrap().get::<_, i64>(0), 2);
    assert_eq!(w.client().query_one("SELECT count(*) FROM sepia.invites", &[]).unwrap().get::<_, i64>(0), 0);
    assert!(w.audit().contains("setup.read {} refused"), "a refused look is on the record");
}

#[test]
fn guard_a_token_changes_nothing_but_through_the_tools_and_ends_with_the_password() {
    let w = Served::start(Some(WITH_TYPES));
    let admin = w.first_admin("rosa");
    // Another admin, with a token for their AI, and an account's own.
    let top = w.compiled.ontology.levels.last().unwrap().clone();
    let ivo = w.person("ivo", &top, &[]);
    let (status, made) = w.post("/api/me/ai-tokens", &ivo, json!({ "name": "Claude Code" }));
    assert_eq!(status, 200, "{made}");
    let ai = format!("Authorization: Bearer {}\r\n", made["token"].as_str().unwrap());
    let service = actors::add(&mut w.client(), &w.compiled.ontology, "bot", "service", &top, &[], None).unwrap();
    let service = format!("Authorization: Bearer {service}\r\n");

    // It reads as them, but can't become them: not with a password, for them or anyone, nor by any other change.
    assert_eq!(w.get("/api/settings", &ai).0, 200);
    let new = "a-password-an-ai-made-up";
    for (path, body) in [
        ("settings", json!({ "do": "change_account", "id": "ivo", "password": new })),
        ("settings", json!({ "do": "change_account", "id": "rosa", "password": new })),
        ("settings", json!({ "do": "add_person", "id": "mallory", "level": top, "password": new })),
        ("access", json!({ "do": "rotate_scim_token" })),
        ("setups", json!({ "setup": "ai", "do": "turn_on" })),
        ("mail", json!({ "do": "save" })),
        ("slack", json!({ "do": "save" })),
        ("discord", json!({ "do": "save" })),
        ("teams", json!({ "do": "save" })),
        ("agents", json!({ "id": "helper" })),
        ("studio/runners", json!({ "do": "add" })),
        ("me/ai-tokens", json!({ "name": "Another" })),
        ("manager/onboardings", json!({ "roll_back": "x" })),
        ("manager/onboardings/change", json!({ "do": "approve" })),
        ("manager/sources/login", json!({ "name": "erp" })),
        ("manager/managed/mail", json!({})),
        ("manager/mail/sending", json!({})),
    ] {
        for who in [&ai, &service] {
            let (status, refused) = w.post(&format!("/api/{path}"), who, body.clone());
            assert_eq!((status, refused["error"].as_str()), (403, Some("signed_in_person_only")), "{path}: {refused}");
        }
    }
    for name in ["ivo", "rosa"] {
        assert_eq!(w.post("/api/sign-in", "", json!({ "name": name, "password": new })).0, 401, "{name}'s password was changed");
    }
    assert_eq!(w.client().query_one("SELECT count(*) FROM sepia.actors", &[]).unwrap().get::<_, i64>(0), 3);
    // Each try is on the record as theirs, through the API.
    let refused = "SELECT count(*) FROM sepia.audit WHERE actor_id = 'ivo' AND through = 'api' AND outcome = 'signed_in_person_only'";
    assert_eq!(w.client().query_one(refused, &[]).unwrap().get::<_, i64>(0), 17);

    // A new password ends the tokens made with the old one, and so does disabling the account, for good.
    assert_eq!(w.post("/api/settings", &admin, json!({ "do": "change_account", "id": "ivo", "password": PASSWORD })).0, 200);
    assert_eq!((w.get("/api/me", &ai).0, w.get("/api/me", &ivo).0), (401, 401));
    let ai = format!("Authorization: Bearer {}\r\n", actors::make_ai_token(&mut w.client(), "ivo", "Claude Code").unwrap().1);
    assert_eq!(w.get("/api/me", &ai).0, 200);
    for disabled in [true, false] {
        assert_eq!(w.post("/api/settings", &admin, json!({ "do": "change_account", "id": "ivo", "disabled": disabled })).0, 200);
        assert_eq!(w.get("/api/me", &ai).0, 401, "disabled: {disabled}");
    }
    // A service that's switched off and on again keeps its own.
    for (disabled, status) in [(true, 401), (false, 200)] {
        assert_eq!(w.post("/api/settings", &admin, json!({ "do": "change_account", "id": "bot", "disabled": disabled })).0, 200);
        assert_eq!(w.get("/api/me", &service).0, status);
    }
}

#[test]
fn guard_setup_refuses_anyone_but_the_first_admin() {
    let w = Served::start(None);
    assert_eq!(w.get("/api/first-run", ""), (200, json!({ "first_admin": true, "setup": true })));
    // Before anyone signs in, setup can't be read or changed at all.
    assert_eq!(w.get("/api/setup", "").0, 401);
    assert_eq!(w.post("/api/setup", "", json!({ "do": "skip" })).0, 401);

    let admin = w.first_admin("rosa");
    let (_, me) = w.get("/api/me", &admin);
    assert_eq!(me["setup"], json!({ "open": true, "card": false, "left": ["model", "workspace", "data", "team"] }), "{me}");

    // Another person cleared for everything, who may manage as much as the first admin, isn't told of it.
    let top = w.compiled.ontology.levels.last().unwrap().clone();
    let ivo = w.person("ivo", &top, &[]);
    let (_, me) = w.get("/api/me", &ivo);
    assert_eq!(me["may_manage"], true, "{me}");
    assert_eq!(me["setup"], Value::Null, "{me}");
    // Nor someone at a lower level.
    let ida = w.person("ida", "internal", &[]);
    // Nor a service with a token, cleared for everything.
    let token = actors::add(&mut w.client(), &w.compiled.ontology, "bot", "service", &top, &[], None).unwrap();
    let bearer = format!("Authorization: Bearer {token}\r\n");
    // A token changes nothing here, whoever's it is.
    let (status, refused) = w.post("/api/setup", &bearer, json!({ "do": "skip" }));
    assert_eq!((status, refused["error"].as_str()), (403, Some("signed_in_person_only")), "{refused}");
    assert_eq!(w.get("/api/setup", &bearer).0, 404);
    for who in [&ivo, &ida] {
        assert_eq!(w.get("/api/setup", who).0, 404, "{who}");
        for what in ["website", "workspace", "model", "data", "team", "skip", "dismiss", "invite"] {
            let (status, refused) = w.post("/api/setup", who, json!({ "do": what, "language": "de", "firm": "Someone else's", "website": "firm.example", "people": [{ "email": "x@firm.example", "level": "admin" }] }));
            assert_eq!((status, refused["error"].as_str()), (404, Some("no_setup")), "{what} by {who}: {refused}");
        }
    }
    // None of those changed it, or made anyone, or set the workspace's language or firm.
    let kept: Value = w.client().query_one("SELECT value FROM sepia.settings WHERE key = 'setup'", &[]).unwrap().get(0);
    assert_eq!(kept, json!({ "admin": "rosa", "done": ["account"] }));
    assert_eq!(w.client().query_one("SELECT count(*) FROM sepia.settings WHERE key IN ('language', 'firm')", &[]).unwrap().get::<_, i64>(0), 0);
    assert_eq!(w.client().query_one("SELECT count(*) FROM sepia.invites", &[]).unwrap().get::<_, i64>(0), 0);
    // And each try is on the record as refused.
    assert!(w.audit().lines().filter(|l| l.starts_with("setup.") && l.ends_with("refused")).count() >= 2 * 9);

    // Once the first admin may no longer manage, as when they're lowered, setup is gone for them too.
    w.client().execute("UPDATE sepia.actors SET level = 'internal' WHERE id = 'rosa'", &[]).unwrap();
    let (_, me) = w.get("/api/me", &admin);
    assert_eq!(me["setup"], Value::Null, "{me}");
    assert_eq!(w.get("/api/setup", &admin).0, 404);
}

#[test]
fn the_first_admin_walks_the_steps_and_setup_completes() {
    let w = Served::start(None);
    let admin = w.first_admin("rosa");
    let (status, read) = w.get("/api/setup", &admin);
    assert_eq!(status, 200, "{read}");
    assert_eq!(read["done"], json!(["account"]));
    assert_eq!(read["levels"], json!(["public", "internal", "confidential", "restricted"]));

    // German for everyone who hasn't chosen, the firm's name in its profile, and the workspace's name.
    let (status, done) = w.post("/api/setup", &admin, json!({ "do": "workspace", "language": "de", "firm": "Agentur Nordlicht", "workspace": "Nordlicht" }));
    assert_eq!(status, 200, "{done}");
    let (_, me) = w.get("/api/me", &admin);
    assert_eq!((me["language"].as_str(), me["workspace"].as_str()), (Some("de"), Some("Nordlicht")), "{me}");
    let firm: Value = w.client().query_one("SELECT value FROM sepia.settings WHERE key = 'firm'", &[]).unwrap().get(0);
    assert_eq!(firm["legal_name"], "Agentur Nordlicht");
    // A language that isn't one, or a name with a line break, is refused and changes nothing.
    assert_eq!(w.post("/api/setup", &admin, json!({ "do": "workspace", "language": "fr" })).0, 400);
    assert_eq!(w.post("/api/setup", &admin, json!({ "do": "workspace", "language": "en", "workspace": "two\nlines" })).0, 400);
    assert_eq!(w.get("/api/me", &admin).1["language"], "de");
    // A website is only ever one on the internet: an address inside the firm is refused as one that isn't there is.
    let refused = |site: &str| w.post("/api/setup", &admin, json!({ "do": "website", "website": site, "language": "de" }));
    let inside = refused("https://127.0.0.1");
    assert_eq!(inside.0, 400, "{}", inside.1);
    assert_eq!(refused("10.0.0.5"), inside);
    assert_eq!(refused("nobody.invalid"), inside);

    // No model now. Naming one that isn't there is refused.
    assert_eq!(w.post("/api/setup", &admin, json!({ "do": "model", "endpoint": "nothing-here" })).0, 400);
    assert_eq!(w.post("/api/setup", &admin, json!({ "do": "model" })).0, 200);

    // Skipping ends the frame, and Home's card lists the steps left, until it's dismissed.
    assert_eq!(w.post("/api/setup", &admin, json!({ "do": "skip" })).0, 200);
    let (_, me) = w.get("/api/me", &admin);
    assert_eq!(me["setup"], json!({ "open": false, "card": true, "left": ["data", "team"] }), "{me}");
    assert_eq!(w.post("/api/setup", &admin, json!({ "do": "dismiss" })).0, 200);
    assert_eq!(w.get("/api/me", &admin).1["setup"], json!({ "open": false, "card": false, "left": ["data", "team"] }));
    // It can still be finished from /setup.
    assert_eq!(w.get("/api/setup", &admin).0, 200);

    // The data step keeps only what to say of what was set up, checked: only its own kinds.
    assert_eq!(w.post("/api/setup", &admin, json!({ "do": "data", "made": [{ "what": "rm -rf", "names": [] }] })).0, 400);
    assert_eq!(w.post("/api/setup", &admin, json!({ "do": "data", "made": [{ "what": "apps", "names": ["CRM"] }] })).0, 400);
    let (status, done) = w.post("/api/setup", &admin, json!({ "do": "data", "made": [{ "what": "import", "names": ["clients.csv"], "count": 12, "state": "live" }] }));
    assert_eq!(status, 200, "{done}");
    assert_eq!(done["left"], json!(["team"]));
    // An invite is no step, so it leaves setup where it was.
    let (status, done) = w.post("/api/setup", &admin, json!({ "do": "invite", "people": [{ "email": "ida@firm.example", "level": "internal" }] }));
    assert_eq!((status, &done["left"]), (200, &json!(["team"])), "{done}");
    assert_eq!(w.post("/api/setup", &admin, json!({ "do": "apps" })).0, 400);

    // The team is the last: setup is complete, and gone for good.
    let (_, done) = w.post("/api/setup", &admin, json!({ "do": "team" }));
    assert_eq!(done["complete"], true, "{done}");
    assert_eq!(w.get("/api/me", &admin).1["setup"], Value::Null);
    assert_eq!(w.get("/api/setup", &admin).0, 404);
    assert_eq!(w.post("/api/setup", &admin, json!({ "do": "skip" })).0, 404);
    // Each step is on the record.
    let audit = w.audit();
    for what in ["setup.workspace", "setup.model", "setup.skip", "setup.dismiss", "setup.data", "setup.team"] {
        assert!(audit.lines().any(|l| l.starts_with(what) && l.ends_with(" ok")), "{what} isn't on the record as done:\n{audit}");
    }
}

#[test]
fn an_invite_link_works_once_and_is_in_no_record() {
    let w = Served::start(None);
    let admin = w.first_admin("rosa");
    // A role is admin or one of the levels, and an address has to be one.
    assert_eq!(w.post("/api/setup", &admin, json!({ "do": "invite", "people": [{ "email": "ida@firm.example", "level": "boss" }] })).0, 400);
    assert_eq!(w.post("/api/setup", &admin, json!({ "do": "invite", "people": [{ "email": "not an address", "level": "internal" }] })).0, 400);
    assert_eq!(w.client().query_one("SELECT count(*) FROM sepia.actors", &[]).unwrap().get::<_, i64>(0), 1, "a refused invite makes nobody");

    let (status, made) = w.post(
        "/api/setup",
        &admin,
        json!({ "do": "invite", "people": [{ "email": "Ida.Berg@firm.example", "level": "internal" }, { "email": "sam@firm.example", "level": "admin" }] }),
    );
    assert_eq!(status, 200, "{made}");
    let invited = made["invited"].as_array().unwrap();
    assert_eq!(invited.len(), 2);
    assert_eq!((invited[0]["name"].as_str(), invited[1]["name"].as_str()), (Some("ida.berg"), Some("sam")));
    let links: Vec<String> = invited.iter().map(|p| p["link"].as_str().unwrap().to_string()).collect();
    let secret = links[0].trim_start_matches("/invite/").to_string();
    // Each is made at the clearance asked for, with no password, and their address kept for mail.
    let row = w.client().query_one("SELECT level, compartments, password_hash IS NULL FROM sepia.actors WHERE id = 'ida.berg'", &[]).unwrap();
    assert_eq!((row.get::<_, String>(0), row.get::<_, Vec<String>>(1), row.get::<_, bool>(2)), ("internal".to_string(), Vec::new(), true));
    assert_eq!(w.client().query_one("SELECT level FROM sepia.actors WHERE id = 'sam'", &[]).unwrap().get::<_, String>(0), "restricted");
    assert_eq!(w.client().query_one("SELECT mail_address FROM sepia.actors WHERE id = 'ida.berg'", &[]).unwrap().get::<_, String>(0), "Ida.Berg@firm.example");
    // The same address again is refused.
    assert_eq!(w.post("/api/setup", &admin, json!({ "do": "invite", "people": [{ "email": "ida.berg@firm.example", "level": "internal" }] })).0, 400);

    // Its link says whose it is, and choosing a password with it signs them in.
    assert_eq!(w.get(&format!("/api/invite/{secret}"), ""), (200, json!({ "name": "ida.berg", "full_name": null, "workspace": null })));
    // A password too short is refused, and the link still works.
    assert_eq!(w.post(&format!("/api/invite/{secret}"), "", json!({ "password": "short" })).0, 400);
    // Only from Sepia's own page.
    let (status, _, _) = request(w.port, "POST", &format!("/api/invite/{secret}"), "Content-Type: application/json\r\n", &json!({ "password": PASSWORD }).to_string());
    assert_eq!(status, 403);
    let (status, head, body) = request(w.port, "POST", &format!("/api/invite/{secret}"), FROM_SEPIA, &json!({ "password": PASSWORD }).to_string());
    assert_eq!(status, 200, "{body}");
    let ida = login_from(&head);
    assert_eq!(w.get("/api/me", &ida).1["id"], "ida.berg");
    // They're not the first admin, so setup isn't theirs.
    assert_eq!(w.get("/api/me", &ida).1["setup"], Value::Null);

    // Used, it opens nothing, the same as one that never was.
    let never = "0".repeat(64);
    for link in [secret.as_str(), never.as_str(), "short"] {
        assert_eq!(w.get(&format!("/api/invite/{link}"), "").0, 404, "{link}");
        let (status, refused) = w.post(&format!("/api/invite/{link}"), "", json!({ "password": "another-long-password" }));
        assert_eq!((status, refused["error"].as_str()), (404, Some("not_found")), "{link}");
    }
    // The password they chose is still theirs.
    assert_eq!(request(w.port, "POST", "/api/sign-in", FROM_SEPIA, &json!({ "name": "ida.berg", "password": PASSWORD }).to_string()).0, 200);

    // An ended link opens nothing either.
    let other = links[1].trim_start_matches("/invite/").to_string();
    w.client().execute("UPDATE sepia.invites SET ends_at = now() - interval '1 minute' WHERE person = 'sam'", &[]).unwrap();
    assert_eq!(w.get(&format!("/api/invite/{other}"), "").0, 404);

    // No link, and no address, is in the audit log or kept in the store as it was given.
    let audit = w.audit();
    let kept: String = w.client().query("SELECT t::text FROM sepia.invites t", &[]).unwrap().iter().map(|r| r.get::<_, String>(0)).collect();
    for link in [&secret, &other] {
        assert!(!audit.contains(link.as_str()), "a link is on the record");
        assert!(!kept.contains(link.as_str()), "a link is kept as it was given");
    }
    assert!(!audit.contains("firm.example"), "an address is on the record:\n{audit}");
    assert!(audit.contains("invite.accept {} ok") && audit.contains("invite.accept {} not_found"), "{audit}");
}

#[test]
fn someone_is_added_by_name_and_role_and_chooses_their_password_on_a_link() {
    let w = Served::start(None);
    let rosa = w.first_admin("rosa");
    let change = |who: &str, body: Value| w.post("/api/settings", who, body);
    // A refusal is in the answer, with why.
    let refuses = |who: &str, body: Value| w.post("/api/settings", who, body).1["error"].as_str().map(str::to_string);
    let of = |id: &str| {
        let row = w.client().query_one("SELECT level, compartments, role FROM sepia.actors WHERE id = $1", &[&id]).unwrap();
        (row.get::<_, String>(0), row.get::<_, Vec<String>>(1), row.get::<_, Option<String>>(2))
    };
    let compartments: Vec<String> = serde_json::from_value(w.get("/api/settings", &rosa).1["compartments"].clone()).unwrap();

    // A role says what new people in it may read, in the model's own words only, and is named by its name.
    assert_eq!(refuses(&rosa, json!({ "do": "add_role", "name": "Buyer", "spaces": ["decisions"], "level": "boss" })).as_deref(), Some("refused"));
    assert_eq!(refuses(&rosa, json!({ "do": "add_role", "name": "Buyer", "spaces": ["decisions"], "compartments": ["nothing"] })).as_deref(), Some("refused"));
    let (status, role) = change(&rosa, json!({ "do": "add_role", "name": "Buyer", "spaces": ["decisions"], "level": "internal", "compartments": compartments }));
    assert_eq!((status, role["added"].as_str()), (200, Some("buyer")), "{role}");
    assert_eq!(refuses(&rosa, json!({ "do": "add_role", "name": "Guest", "spaces": [] })), None);

    // Added in it, they may read that and no more. In a role that says nothing, or in none, it's the least there is.
    let (status, ida) = change(&rosa, json!({ "do": "add_person", "name": "Ida Größe", "role": "buyer", "invite": true }));
    assert_eq!((status, ida["added"].as_str(), ida["days"].as_i64()), (200, Some("ida.groesse"), Some(7)), "{ida}");
    assert_eq!(of("ida.groesse"), ("internal".to_string(), compartments, Some("buyer".to_string())));
    let least = w.get("/api/settings", &rosa).1["levels"][0].as_str().unwrap().to_string();
    for (name, role) in [("Gast", json!("guest")), ("Niemand", Value::Null)] {
        assert_eq!(refuses(&rosa, json!({ "do": "add_person", "name": name, "role": role })), None);
        assert_eq!((of(&name.to_lowercase()).0, of(&name.to_lowercase()).1), (least.clone(), Vec::new()), "{name}");
    }
    // A role that isn't there adds nobody.
    assert_eq!(refuses(&rosa, json!({ "do": "add_person", "name": "Otto", "role": "boss" })).as_deref(), Some("refused"));
    assert_eq!(w.client().query_one("SELECT count(*) FROM sepia.actors WHERE id = 'otto'", &[]).unwrap().get::<_, i64>(0), 0);
    // What a role gives changes nobody who's in it.
    assert_eq!(refuses(&rosa, json!({ "do": "change_role", "id": "buyer", "level": "restricted" })), None);
    assert_eq!(of("ida.groesse").0, "internal");

    // The link knows their name. A new one ends it, and the password chosen on that signs them in.
    let secret = |made: &Value| made["link"].as_str().unwrap().trim_start_matches("/invite/").to_string();
    let first = secret(&ida);
    assert_eq!(w.get(&format!("/api/invite/{first}"), "").1["full_name"], "Ida Größe");
    let (status, again) = change(&rosa, json!({ "do": "invite", "id": "ida.groesse" }));
    assert_eq!(status, 200, "{again}");
    assert_eq!(w.get(&format!("/api/invite/{first}"), "").0, 404);
    let accept = |link: &str| request(w.port, "POST", &format!("/api/invite/{link}"), FROM_SEPIA, &json!({ "password": PASSWORD }).to_string());
    let (status, head, body) = accept(&secret(&again));
    assert_eq!(status, 200, "{body}");
    let signed_in = login_from(&head);
    assert_eq!(w.get("/api/me", &signed_in).1["name"], "Ida Größe");

    // Someone who may not manage makes no link and adds nobody, not even for themselves.
    for body in [json!({ "do": "invite", "id": "rosa" }), json!({ "do": "add_person", "name": "Eve", "level": "restricted", "invite": true })] {
        let (_, refused) = change(&signed_in, body);
        assert_eq!(refused["error"], "not_a_manager", "{refused}");
        assert_eq!(refused["link"], Value::Null);
    }
    // One used to choose a new password ends whatever was signed in with the old. A disabled account gets none.
    let (_, forgot) = change(&rosa, json!({ "do": "invite", "id": "ida.groesse" }));
    assert_eq!(accept(&secret(&forgot)).0, 200);
    assert_eq!(w.get("/api/me", &signed_in).0, 401);
    assert_eq!(refuses(&rosa, json!({ "do": "change_account", "id": "ida.groesse", "disabled": true })), None);
    assert_eq!(refuses(&rosa, json!({ "do": "invite", "id": "ida.groesse" })).as_deref(), Some("refused"));

    let audit = w.audit();
    for link in [first, secret(&again), secret(&forgot)] {
        assert!(!audit.contains(&link), "a link is on the record");
    }
}

/// Asks a tool over HTTP, as Sepia's screens do, and gives its answer.
fn tool(w: &Served, who: &str, name: &str, args: Value) -> Value {
    let (status, answer) = w.post(&format!("/tools/{name}"), who, args);
    assert_eq!(status, 200, "{answer}");
    answer
}

#[test]
fn a_person_gives_their_name_in_setup_and_as_they_accept_an_invite() {
    let w = Served::start(None);
    // A name on more than one line is refused, and the code still works.
    let refused = json!({ "code": first_run::shown(&w.code), "name": "rosa", "full_name": "Rosa\nAdmin", "password": PASSWORD }).to_string();
    let (status, _, body) = request(w.port, "POST", "/api/first-run", FROM_SEPIA, &refused);
    assert_eq!(status, 400, "{body}");
    assert!(!body.contains("Rosa"), "a refusal says the name back: {body}");
    let made = json!({ "code": first_run::shown(&w.code), "name": "rosa", "full_name": "  Rosa   Admin ", "password": PASSWORD }).to_string();
    let (status, head, body) = request(w.port, "POST", "/api/first-run", FROM_SEPIA, &made);
    assert_eq!(status, 200, "{body}");
    let rosa = login_from(&head);
    assert_eq!(w.get("/api/me", &rosa).1["name"], "Rosa Admin");

    // An invited person gives theirs as they accept.
    let (_, invited) = w.post("/api/setup", &rosa, json!({ "do": "invite", "people": [{ "email": "ida@firm.example", "level": "internal" }] }));
    let secret = invited["invited"][0]["link"].as_str().unwrap().trim_start_matches("/invite/").to_string();
    let (status, head, body) = request(w.port, "POST", &format!("/api/invite/{secret}"), FROM_SEPIA, &json!({ "password": PASSWORD, "full_name": "Ida Berg" }).to_string());
    assert_eq!(status, 200, "{body}");
    let ida = login_from(&head);
    assert_eq!(w.get("/api/me", &ida).1["name"], "Ida Berg");

    // Settings' people show each person's name.
    let (_, settings) = w.get("/api/settings", &rosa);
    let named = |id: &str| settings["accounts"].as_array().unwrap().iter().find(|a| a["id"] == id).unwrap()["name"].clone();
    assert_eq!((named("rosa"), named("ida")), (json!("Rosa Admin"), json!("Ida Berg")));

    // Each person changes their own; only a manager changes anyone's, and an empty name takes it away.
    assert_eq!(tool(&w, &ida, "set_name", json!({ "name": "Ida B. Berg" }))["name"], "Ida B. Berg");
    assert_eq!(tool(&w, &ida, "set_name", json!({ "person": "rosa", "name": "Someone Else" }))["error"], "only_your_own");
    assert_eq!(w.get("/api/me", &rosa).1["name"], "Rosa Admin");
    assert_eq!(tool(&w, &rosa, "set_name", json!({ "person": "ida", "name": "Ida Berg" }))["name"], "Ida Berg");
    assert_eq!(w.post("/api/settings", &rosa, json!({ "do": "change_account", "id": "ida", "name": "" })).0, 200);
    assert_eq!(w.get("/api/me", &ida).1["name"], Value::Null);
    // Every change is on the record.
    let audit = w.audit();
    assert!(audit.contains("set_name {\"name\": \"Ida B. Berg\"} ok"), "{audit}");
    assert!(audit.contains("set_name {\"name\": \"Someone Else\", \"person\": \"rosa\"} refused"), "{audit}");
}

#[test]
fn guard_a_name_is_only_shown_to_readers_who_may_see_that_person_today() {
    let w = Served::start(None);
    let rosa = w.first_admin("rosa");
    tool(&w, &rosa, "set_name", json!({ "name": "Rosa Admin" }));
    let ida = w.person("ida", "public", &[]);
    tool(&w, &ida, "set_name", json!({ "name": "Ida Berg" }));
    // An agent, and a program with Ida's token.
    let agent = actors::add(&mut w.client(), &w.compiled.ontology, "helper", "agent", "public", &[], None).unwrap();
    let (_, ida_token) = actors::make_ai_token(&mut w.client(), "ida", "a script").unwrap();

    // A colleague sees the names of the people they ask about, who see each other's sign-in names on notes, decisions
    // and work today. An agent, a service and an account that doesn't exist have none.
    let seen = tool(&w, &ida, "people", json!({ "ids": ["rosa", "helper", "nobody", "ida"] }));
    assert_eq!(seen["people"], json!({ "rosa": "Rosa Admin", "ida": "Ida Berg" }));
    // Nobody but a manager lists everyone: it names only those asked about, and not too many at once.
    assert_eq!(tool(&w, &ida, "people", json!({}))["people"], json!({}));
    let many: Vec<String> = (0..201).map(|n| format!("p{n}")).collect();
    assert_eq!(tool(&w, &ida, "people", json!({ "ids": many }))["error"], "too_many");

    // An agent, and a program with a person's token, are told nothing of anyone's name.
    for who in [format!("Authorization: Bearer {agent}\r\n"), format!("Authorization: Bearer {ida_token}\r\n")] {
        for (name, args) in [("people", json!({ "ids": ["rosa", "ida"] })), ("set_name", json!({ "name": "Mallory" }))] {
            let (status, answer) = w.post(&format!("/tools/{name}"), &who, args);
            // A model working for a person is stopped before it writes, so changing a name may be refused as `reads_only`.
            assert!(status == 200 && matches!(answer["error"].as_str(), Some("people_only" | "reads_only")), "{name}: {answer}");
            assert!(!answer.to_string().contains("Rosa") && !answer.to_string().contains("Ida Berg"), "{answer}");
        }
    }
    assert_eq!(w.get("/api/me", &ida).1["name"], "Ida Berg", "a refused change changed nothing");

    // Their own account says only their own name, and Settings' list of everyone is a manager's.
    let (_, me) = w.get("/api/me", &ida);
    assert!(!me.to_string().contains("Rosa Admin"), "{me}");
    let (status, settings) = w.get("/api/settings", &ida);
    assert_ne!(status, 200);
    assert!(!settings.to_string().contains("Rosa Admin"), "{settings}");
    // Nothing of a name is put in a refusal.
    let refused = tool(&w, &ida, "set_name", json!({ "name": format!("Ida {}", "x".repeat(100)) }));
    assert_eq!(refused["error"], "bad_name");
    assert!(!refused.to_string().contains("xxxx"), "{refused}");
}

#[test]
fn the_first_request_after_a_sync_is_answered_with_its_model() {
    let w = Served::start(None);
    assert_eq!(w.get("/api/first-run", "").1["setup"], true);
    std::fs::write(w.dir.join("ontology.yaml"), WITH_TYPES).unwrap();
    let next = sepia_engine::live::load(&w.dir).unwrap().version;
    // No notice is sent of it, as when a server's connection for notices is down.
    w.client()
        .batch_execute(&format!("INSERT INTO sepia.model_versions (version, language, model) VALUES ('{next}', '0.1', '{{}}'); INSERT INTO sepia.syncs (version) VALUES ('{next}');"))
        .unwrap();
    assert_eq!(w.get("/api/first-run", "").1["setup"], false);
}

#[test]
fn only_a_file_may_be_long() {
    let w = Served::start(Some(WITH_TYPES));
    let long = json!({ "name": "x".repeat(1024 * 1024) });
    let (status, said) = w.post("/api/sign-in", "", long.clone());
    assert_eq!((status, &said["error"]), (413, &json!("too_long")), "{said}");
    assert_eq!(w.post("/tools/import", "", long).0, 401, "one that may be long still needs an account");
}
