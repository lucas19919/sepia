//! The firm's directory: SCIM 2.0 provisioning signed in with a sealed token, the provider's
//! groups mapped to roles and clearance in Settings' Access, and access that ends at once. Against real Postgres, over
//! HTTP as an identity provider and a browser use it, on AdventureWorks' and the CRM's models, so nothing here knows a
//! business. Needs `docker compose up` in `deploy/`.

use crate::store;
use postgres::{Client, NoTls};
use sepia_engine::live::Live;
use sepia_engine::{Engine, actors, directory, settings};
use sepia_http::http;
use sepia_gateway::sealed;
use sepia_ontology::{Compiled, compile_full, read_dir};
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Once};
use std::time::{Duration, Instant};

const TEST_KEY: &str = "5e9a5e9a5e9a5e9a5e9a5e9a5e9a5e9a5e9a5e9a5e9a5e9a5e9a5e9a5e9a5e9a";
static ENV: Once = Once::new();

const DATA: &str = r#"
INSERT INTO sepia.model_versions (version, language, model) VALUES ('{version}', '0.1', '{}');
INSERT INTO sepia.syncs (version) VALUES ('{version}');
"#;

const PASSWORD: &str = "a-long-enough-password";
const FROM_SEPIA: &str = "Content-Type: application/json\r\nX-Sepia: 1\r\n";

/// The two samples every behaviour is checked on.
const SAMPLES: [&str; 2] = ["adventureworks", "crm"];

struct Served {
    compiled: &'static Compiled,
    name: String,
    dsn: String,
    port: u16,
    stop: &'static AtomicBool,
}

impl Served {
    fn start(sample: &str) -> Self {
        ENV.call_once(|| unsafe {
            std::env::set_var(sealed::KEY_ENV, TEST_KEY);
            std::env::set_var("SEPIA_ALLOW_LOCAL_SERVICES", "1");
        });
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples").join(sample);
        let compiled = compile_full(&read_dir(&dir).unwrap()).unwrap_or_else(|o| panic!("{sample}'s model doesn't compile: {:#?}", o.errors));
        let (name, dsn) = store::seeded("directory", &compiled.ontology, &DATA.replace("{version}", &compiled.version));
        let live: &'static Live = Box::leak(Box::new(Live::new(None, compile_full(&read_dir(&dir).unwrap()).unwrap())));
        let compiled: &'static Compiled = Box::leak(Box::new(compiled));
        let server: &'static tiny_http::Server = Box::leak(Box::new(tiny_http::Server::http("127.0.0.1:0").unwrap()));
        let port = server.server_addr().to_ip().unwrap().port();
        let stop: &'static AtomicBool = Box::leak(Box::new(AtomicBool::new(false)));
        let served = dsn.clone();
        std::thread::spawn(move || http::serve_until(server, live, &served, 3, &http::App { dir: None, secure_cookie: false, worker: None, forwarded_for: false }, stop));
        Self { compiled, name, dsn, port, stop }
    }

    fn client(&self) -> Client {
        Client::connect(&self.dsn, NoTls).unwrap()
    }

    fn engine(&self) -> Engine<'_> {
        Engine::open(self.compiled, &self.dsn).unwrap()
    }

    fn levels(&self) -> &[String] {
        &self.compiled.ontology.levels
    }

    fn compartments(&self) -> &[String] {
        &self.compiled.ontology.compartments
    }

    /// Adds a person with a password, gives their token, and signs them in, giving their cookie header.
    fn person(&self, id: &str, level: &str, compartments: &[String]) -> (String, String) {
        let token = actors::add(&mut self.client(), &self.compiled.ontology, id, "person", level, compartments, None).unwrap();
        actors::set_password(&mut self.client(), id, PASSWORD).unwrap();
        (token, self.sign_in(id))
    }

    fn sign_in(&self, id: &str) -> String {
        let (status, head, body) = request(self.port, "POST", "/api/sign-in", FROM_SEPIA, &json!({ "name": id, "password": PASSWORD }).to_string());
        assert_eq!(status, 200, "{body}");
        cookie_from(&head)
    }

    /// Dana, who may manage: the top level and every compartment.
    fn manager(&self) -> (sepia_engine::Actor, String) {
        let top = self.levels().last().unwrap().clone();
        let (token, cookie) = self.person("dana", &top, self.compartments());
        (self.engine().authenticate(&token).unwrap(), cookie)
    }

    fn scim_token(&self, manager: &sepia_engine::Actor) -> String {
        let made = directory::change(&mut self.engine(), manager, &json!({ "do": "rotate_scim_token" }));
        made["token"].as_str().unwrap_or_else(|| panic!("{made}")).to_string()
    }

    fn scim(&self, method: &str, path: &str, token: &str, body: Value) -> (u16, Value) {
        let body = if body.is_null() { String::new() } else { body.to_string() };
        let (status, head, text) = request(self.port, method, &format!("/scim/v2/{path}"), &format!("Authorization: Bearer {token}\r\nContent-Type: application/scim+json\r\n"), &body);
        if status != 204 {
            assert!(head.to_lowercase().contains("content-type: application/scim+json"), "{head}");
        }
        (status, serde_json::from_str(&text).unwrap_or(Value::Null))
    }

    /// Who an account is cleared for now: its level, its compartments and its role.
    fn clearance(&self, id: &str) -> (String, Vec<String>, Option<String>) {
        let row = self.client().query_one("SELECT level, compartments, role FROM sepia.actors WHERE id = $1", &[&id]).unwrap();
        let mut compartments: Vec<String> = row.get(1);
        compartments.sort();
        (row.get(0), compartments, row.get(2))
    }

    fn me(&self, who: &str) -> u16 {
        request(self.port, "GET", "/api/me", who, "").0
    }

    fn access(&self, cookie: &str, body: Value) -> (u16, Value) {
        let (status, _, text) = request(self.port, "POST", "/api/access", &format!("{FROM_SEPIA}{cookie}"), &body.to_string());
        (status, serde_json::from_str(&text).unwrap_or(Value::Null))
    }
}

impl Drop for Served {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        store::drop(&self.name);
    }
}

fn request(port: u16, method: &str, path: &str, headers: &str, body: &str) -> (u16, String, String) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
    write!(stream, "{method} {path} HTTP/1.0\r\n{headers}Content-Length: {}\r\n\r\n{body}", body.len()).unwrap();
    let mut reply = String::new();
    stream.read_to_string(&mut reply).unwrap();
    let status = reply.split_whitespace().nth(1).and_then(|s| s.parse().ok()).unwrap_or(0);
    let (head, rest) = reply.split_once("\r\n\r\n").unwrap_or((&reply, ""));
    (status, head.to_string(), rest.to_string())
}

fn cookie_from(head: &str) -> String {
    let line = head.lines().find(|l| l.to_lowercase().starts_with("set-cookie: sepia_login=")).unwrap_or_else(|| panic!("no login cookie in {head}"));
    format!("Cookie: {}\r\n", line["set-cookie: ".len()..].split(';').next().unwrap())
}

/// A stream of live updates as a browser holds it, and whether it has ended.
struct Stream {
    seen: Arc<Mutex<String>>,
    ended: Arc<AtomicBool>,
}

impl Stream {
    fn open(port: u16, who: &str) -> Self {
        let mut socket = TcpStream::connect(("127.0.0.1", port)).unwrap();
        write!(socket, "GET /api/events HTTP/1.1\r\nHost: 127.0.0.1\r\nAccept: text/event-stream\r\n{who}\r\n").unwrap();
        let (seen, ended) = (Arc::new(Mutex::new(String::new())), Arc::new(AtomicBool::new(false)));
        let (into, done) = (seen.clone(), ended.clone());
        std::thread::spawn(move || {
            let mut buffer = [0u8; 4096];
            while let Ok(n) = socket.read(&mut buffer) {
                if n == 0 {
                    break;
                }
                into.lock().unwrap().push_str(&String::from_utf8_lossy(&buffer[..n]));
            }
            done.store(true, Ordering::SeqCst);
        });
        let stream = Self { seen, ended };
        let started = Instant::now();
        while !stream.seen.lock().unwrap().contains(": open") {
            assert!(started.elapsed() < Duration::from_secs(30), "the stream didn't open: {}", stream.seen.lock().unwrap());
            std::thread::sleep(Duration::from_millis(25));
        }
        stream
    }

    /// Whether it ended within `most`, which is far less than the 25 seconds a stream's sign-in is checked again in: the
    /// connection closed, or the chunked answer's end came.
    fn ends_within(&self, most: Duration) -> bool {
        let started = Instant::now();
        while started.elapsed() < most {
            if self.ended.load(Ordering::SeqCst) || self.seen.lock().unwrap().contains("0\r\n\r\n") {
                return true;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        false
    }
}

#[test]
fn scim_provisions_people_and_groups_and_their_mapped_groups_decide_their_clearance() {
    for sample in SAMPLES {
        let s = Served::start(sample);
        let (dana, dana_cookie) = s.manager();
        let token = s.scim_token(&dana);
        let levels = s.levels().to_vec();
        let (first, finance) = (s.compartments()[0].clone(), "finance".to_string());
        assert!(s.compartments().contains(&finance), "{sample} has a finance compartment");

        // Only the SCIM token signs in: none, a wrong one, or a person's own token gets 401.
        assert_eq!(request(s.port, "GET", "/scim/v2/Users", "", "").0, 401, "{sample}");
        assert_eq!(s.scim("GET", "Users", "scim_wrong", Value::Null).0, 401);
        let (status, config) = s.scim("GET", "ServiceProviderConfig", &token, Value::Null);
        assert_eq!((status, &config["patch"]["supported"]), (200, &json!(true)), "{config}");

        // The provider creates Ada. She's a person with no password, at the lowest level, named from her userName.
        let ada = json!({
            "schemas": ["urn:ietf:params:scim:schemas:core:2.0:User"], "userName": "ada.lovelace@firm.test", "externalId": "idp-ada",
            "name": { "givenName": "Ada", "familyName": "Lovelace" }, "emails": [{ "value": "ada.lovelace@firm.test", "type": "work", "primary": true }],
            "active": true, "title": "Analyst",
        });
        let (status, made) = s.scim("POST", "Users", &token, ada.clone());
        assert_eq!(status, 201, "{made}");
        assert_eq!((made["id"].as_str(), made["active"].as_bool(), made["externalId"].as_str()), (Some("ada.lovelace"), Some(true), Some("idp-ada")), "{made}");
        assert_eq!(s.clearance("ada.lovelace"), (levels[0].clone(), Vec::new(), None));
        // Made twice, it's the same userName, and refused; a filter on it finds her, whatever its case.
        assert_eq!(s.scim("POST", "Users", &token, ada).0, 409);
        let (_, found) = s.scim("GET", "Users?filter=userName%20eq%20%22ADA.Lovelace%40firm.test%22", &token, Value::Null);
        assert_eq!((found["totalResults"].as_i64(), found["Resources"][0]["id"].as_str()), (Some(1), Some("ada.lovelace")), "{found}");
        assert_eq!(s.scim("GET", "Users?filter=title%20co%20%22a%22", &token, Value::Null).0, 400);
        // The first admin, never linked to the provider, is out of SCIM's reach.
        let (_, everyone) = s.scim("GET", "Users", &token, Value::Null);
        assert_eq!(everyone["totalResults"], 1, "{everyone}");
        assert_eq!(s.scim("GET", "Users/dana", &token, Value::Null).0, 404);

        // Entra's PATCH and a PUT change her, and attributes Sepia doesn't keep are dropped.
        let patch = json!({ "schemas": ["urn:ietf:params:scim:api:messages:2.0:PatchOp"], "Operations": [
            { "op": "Replace", "path": "displayName", "value": "Ada L." },
            { "op": "Add", "path": "emails[type eq \"work\"].value", "value": "ada@firm.test" },
            { "op": "Replace", "path": "urn:ietf:params:scim:schemas:extension:enterprise:2.0:User:department", "value": "Ops" },
        ]});
        let (status, changed) = s.scim("PATCH", "Users/ada.lovelace", &token, patch);
        assert_eq!((status, changed["displayName"].as_str(), changed["emails"][0]["value"].as_str()), (200, Some("Ada L."), Some("ada@firm.test")), "{changed}");
        let (status, put) = s.scim("PUT", "Users/ada.lovelace", &token, json!({ "userName": "ada.lovelace@firm.test", "name": { "givenName": "Ada" }, "active": true }));
        assert_eq!((status, put["name"]["givenName"].as_str(), put.get("displayName")), (200, Some("Ada"), None), "{put}");

        // Groups come with their members. Until a group is mapped, groups decide nothing.
        let (status, fin) = s.scim("POST", "Groups", &token, json!({ "displayName": "Finance", "externalId": "g-fin", "members": [{ "value": "ada.lovelace" }] }));
        assert_eq!(status, 201, "{fin}");
        let fin = fin["id"].as_str().unwrap().to_string();
        let (_, staff) = s.scim("POST", "Groups", &token, json!({ "displayName": "Staff", "members": [{ "value": "ada.lovelace" }] }));
        let (_, everyone_group) = s.scim("POST", "Groups", &token, json!({ "displayName": "Everyone", "members": [{ "value": "ada.lovelace" }] }));
        assert!(staff["id"].is_string() && everyone_group["id"].is_string());
        assert_eq!(s.scim("POST", "Groups", &token, json!({ "displayName": "Ghosts", "members": [{ "value": "dana" }] })).0, 400, "dana isn't the provider's");
        assert_eq!(s.clearance("ada.lovelace").0, levels[0]);

        // A manager maps Finance, by its provider id, and Staff: Ada gets the highest level and every compartment.
        s.client().execute("INSERT INTO sepia.roles (id, name, spaces) VALUES ('clerk', 'Clerk', '{home,decisions}')", &[]).unwrap();
        let (status, mapped) = s.access(&dana_cookie, json!({ "do": "map_group", "group": "g-fin", "level": levels[2], "compartments": [finance], "role": "clerk" }));
        assert_eq!((status, mapped["raised"].as_i64()), (200, Some(1)), "{mapped}");
        s.access(&dana_cookie, json!({ "do": "map_group", "group": "Staff", "level": levels[1], "compartments": [first] }));
        let mut both = vec![first.clone(), finance.clone()];
        both.sort();
        both.dedup();
        assert_eq!(s.clearance("ada.lovelace"), (levels[2].clone(), both, Some("clerk".to_string())), "{sample}");

        // Nobody raises her past her groups by hand: not even a manager.
        let raised = settings::change(&mut s.engine(), &dana, &json!({ "do": "change_account", "id": "ada.lovelace", "level": levels[3] }));
        assert!(raised["message"].as_str().unwrap_or_default().contains("groups"), "{raised}");

        // Okta removes her from Finance: she's lowered to what Staff gives at once, and her role goes with it. An
        // unmapped group, Everyone, gives nothing.
        let (status, _) = s.scim("PATCH", &format!("Groups/{fin}"), &token, json!({ "Operations": [{ "op": "remove", "path": "members[value eq \"ada.lovelace\"]" }] }));
        assert_eq!(status, 200);
        assert_eq!(s.clearance("ada.lovelace"), (levels[1].clone(), vec![first.clone()], None), "{sample}");
        let (_, group) = s.scim("GET", &format!("Groups/{fin}"), &token, Value::Null);
        assert_eq!(group["members"], json!([]), "{group}");

        // Deactivated, she's disabled; deleted, she's gone from SCIM, and her account stays, disabled, for the record.
        let (status, off) = s.scim("PATCH", "Users/ada.lovelace", &token, json!({ "Operations": [{ "op": "Replace", "path": "active", "value": "False" }] }));
        assert_eq!((status, off["active"].as_bool()), (200, Some(false)), "{off}");
        assert_eq!(s.scim("DELETE", "Users/ada.lovelace", &token, Value::Null).0, 204);
        assert_eq!(s.scim("GET", "Users/ada.lovelace", &token, Value::Null).0, 404);
        let disabled: bool = s.client().query_one("SELECT disabled_at IS NOT NULL FROM sepia.actors WHERE id = 'ada.lovelace'", &[]).unwrap().get(0);
        assert!(disabled);

        // Every call is on the record, as the SCIM token's or, refused, as nobody's, and never with a token in it.
        let lines: Vec<(String, String, Value)> =
            s.client().query("SELECT actor_id, outcome, args FROM sepia.audit WHERE tool = 'scim' ORDER BY id", &[]).unwrap().iter().map(|r| (r.get(0), r.get(1), r.get(2))).collect();
        assert!(lines.iter().filter(|(who, outcome, _)| who == "anonymous" && outcome == "not_authorised").count() >= 2, "{lines:?}");
        assert!(lines.iter().filter(|(who, outcome, _)| who == "scim:directory" && outcome == "asked").count() >= 15, "{lines:?}");
        let everything: String = s.client().query("SELECT args::text FROM sepia.audit", &[]).unwrap().iter().map(|r| r.get::<_, String>(0)).collect();
        assert!(!everything.contains(&token) && !everything.contains("scim_wrong"), "a token is on the record");
    }
}

#[test]
fn deactivating_someone_over_scim_ends_their_sessions_streams_and_tokens_at_once() {
    for sample in SAMPLES {
        let s = Served::start(sample);
        let (dana, _) = s.manager();
        let token = s.scim_token(&dana);
        let level = s.levels()[1].clone();
        let (bo_token, bo_cookie) = s.person("bo", &level, &[]);
        settings::change(&mut s.engine(), &dana, &json!({ "do": "change_account", "id": "bo", "external_id": "bo@firm.test" }));
        let stream = Stream::open(s.port, &bo_cookie);
        let bearer = format!("Authorization: Bearer {bo_token}\r\n");
        assert_eq!((s.me(&bo_cookie), s.me(&bearer)), (200, 200));
        assert!(s.engine().call_with_token(&bo_token, "search", &json!({ "query": "x" })).get("error").is_none_or(|e| e != "not_authorised"));

        // The provider finds Bo by his userName, and deactivates him as Okta does, with no path.
        let (_, found) = s.scim("GET", "Users?filter=userName%20eq%20%22bo%40firm.test%22", &token, Value::Null);
        assert_eq!(found["Resources"][0]["id"], "bo", "{found}");
        let (status, _) = s.scim("PATCH", "Users/bo", &token, json!({ "Operations": [{ "op": "replace", "value": { "active": false } }] }));
        assert_eq!(status, 200);

        // Straight away: his browser's sign-in, his token over HTTP and over MCP, and his open stream are all ended.
        assert_eq!(s.me(&bo_cookie), 401, "{sample}: the session still works");
        assert_eq!(s.me(&bearer), 401, "{sample}: the token still works over HTTP");
        assert_eq!(s.engine().call_with_token(&bo_token, "search", &json!({ "query": "x" }))["error"], "not_authorised", "the token still works over MCP");
        assert!(stream.ends_within(Duration::from_secs(3)), "{sample}: the stream stayed open");

        // Made active again, his account works, but the old sign-in and token never come back.
        let (status, on) = s.scim("PATCH", "Users/bo", &token, json!({ "Operations": [{ "op": "replace", "path": "active", "value": true }] }));
        assert_eq!((status, on["active"].as_bool()), (200, Some(true)));
        assert_eq!((s.me(&bo_cookie), s.me(&bearer)), (401, 401));
        assert_eq!(s.me(&s.sign_in("bo")), 200);

        // The last person who may manage is never deactivated or deleted over SCIM.
        settings::change(&mut s.engine(), &dana, &json!({ "do": "change_account", "id": "dana", "external_id": "dana@firm.test" }));
        let (status, refused) = s.scim("PATCH", "Users/dana", &token, json!({ "Operations": [{ "op": "replace", "path": "active", "value": false }] }));
        assert_eq!((status, refused["scimType"].as_str()), (400, Some("mutability")), "{refused}");
        assert_eq!(s.scim("DELETE", "Users/dana", &token, Value::Null).0, 400);
        assert!(s.engine().authenticate("x").is_err());
        assert!(actors::current(&mut s.client(), &s.compiled.ontology, "dana").is_ok(), "dana was disabled");
    }
}

#[test]
fn only_someone_who_may_manage_reads_or_rotates_the_scim_token_and_it_is_shown_once() {
    let s = Served::start(SAMPLES[0]);
    let (dana, dana_cookie) = s.manager();
    let (eve_token, eve_cookie) = s.person("eve", &s.levels()[1].clone(), &[]);
    let eve = s.engine().authenticate(&eve_token).unwrap();

    // Eve may not manage: she can't read Access's directory, make a token or take it away, over HTTP or in the engine.
    let read = request(s.port, "GET", "/api/access", &eve_cookie, "");
    assert_eq!(read.0, 403, "{}", read.2);
    assert_eq!(s.access(&eve_cookie, json!({ "do": "rotate_scim_token" })).0, 403);
    assert_eq!(s.access(&eve_cookie, json!({ "do": "remove_scim_token" })).0, 403);
    assert_eq!(directory::change(&mut s.engine(), &eve, &json!({ "do": "map_group", "group": "x", "level": s.levels()[3] }))["error"], "not_a_manager");
    assert_eq!(directory::read(&mut s.engine(), &eve)["error"], "not_a_manager");
    let refused: i64 = s.client().query_one("SELECT count(*) FROM sepia.audit WHERE actor_id = 'eve' AND tool LIKE 'access.%' AND outcome = 'refused'", &[]).unwrap().get(0);
    assert_eq!(refused, 5);

    // Dana makes one: it's shown this once, sealed, and never in what Access reads, the record or the store as text.
    let (status, made) = s.access(&dana_cookie, json!({ "do": "rotate_scim_token" }));
    assert_eq!(status, 200, "{made}");
    let first = made["token"].as_str().unwrap().to_string();
    assert!(first.len() >= 64);
    let (status, _, read) = request(s.port, "GET", "/api/access", &dana_cookie, "");
    assert_eq!(status, 200);
    let read: Value = serde_json::from_str(&read).unwrap();
    assert_eq!(read["scim"]["from"], "sealed", "{read}");
    assert_eq!(read["scim"]["made"]["by"], "dana");
    assert!(!read.to_string().contains(&first));
    let stored: String = s.client().query("SELECT args::text FROM sepia.audit UNION ALL SELECT encode(sealed, 'escape') FROM sepia.sealed_keys", &[]).unwrap().iter().map(|r| r.get::<_, String>(0)).collect();
    assert!(!stored.contains(&first), "the token is kept as text somewhere");
    assert_eq!(s.scim("GET", "Users", &first, Value::Null).0, 200);

    // A new one replaces it at once; taken away, SCIM stops.
    let second = s.scim_token(&dana);
    assert_eq!((s.scim("GET", "Users", &first, Value::Null).0, s.scim("GET", "Users", &second, Value::Null).0), (401, 200));
    let _ = dana;
    assert_eq!(s.access(&dana_cookie, json!({ "do": "remove_scim_token" })).0, 200);
    assert_eq!(s.scim("GET", "Users", &second, Value::Null).0, 401);
}

/// Starts a sign-in with the provider, as a browser does: its state, nonce and the cookie that finishes it.
fn start_sign_in(port: u16) -> (String, String, String) {
    let (status, head, _) = request(port, "GET", "/api/sign-in/oidc", "", "");
    assert_eq!(status, 302, "{head}");
    let location = head.lines().find_map(|l| l.strip_prefix("Location: ").or_else(|| l.strip_prefix("location: "))).unwrap().trim().to_string();
    let param = |k: &str| location.split(['?', '&']).find_map(|p| p.strip_prefix(&format!("{k}="))).unwrap().to_string();
    let kept = head.lines().find(|l| l.to_lowercase().starts_with("set-cookie: sepia_oidc=")).unwrap();
    let cookie = kept.split_once('=').unwrap().1.split(';').next().unwrap().to_string();
    (param("state"), param("nonce"), cookie)
}

#[test]
fn losing_a_group_at_sign_in_lowers_the_person_and_ends_their_other_access() {
    for sample in SAMPLES {
        let s = Served::start(sample);
        let (dana, _) = s.manager();
        let levels = s.levels().to_vec();
        let claims = Arc::new(Mutex::new(json!({})));
        let idp = crate::reasoning::fake_identity_provider(claims.clone());
        let issuer = format!("http://127.0.0.1:{idp}");
        let set = settings::change(&mut s.engine(), &dana, &json!({ "do": "set_sign_in", "sign_in": { "name": "Test IdP", "issuer": issuer, "client_id": "sepia", "claim": "email", "redirect": format!("http://127.0.0.1:{}", s.port) } }));
        assert!(set.get("error").is_none(), "{set}");
        let (cy_token, _) = s.person("cy", &levels[0], &[]);
        settings::change(&mut s.engine(), &dana, &json!({ "do": "change_account", "id": "cy", "external_id": "cy@firm.test" }));
        directory::change(&mut s.engine(), &dana, &json!({ "do": "map_group", "group": "Finance", "level": levels[2], "compartments": ["finance"] }));
        directory::change(&mut s.engine(), &dana, &json!({ "do": "map_group", "group": "Staff", "level": levels[1] }));

        let sign_in_with = |groups: &[&str]| -> String {
            let (state, nonce, cookie) = start_sign_in(s.port);
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
            *claims.lock().unwrap() = json!({ "iss": issuer, "aud": "sepia", "sub": "cy-1", "email": "cy@firm.test", "email_verified": true, "iat": now, "exp": now + 300, "nonce": nonce, "groups": groups });
            let (status, head, _) = request(s.port, "GET", &format!("/api/sign-in/oidc/callback?code=abc&state={state}"), &format!("Cookie: sepia_oidc={cookie}\r\n"), "");
            assert_eq!(status, 302, "{head}");
            cookie_from(&head)
        };

        // Signed in with Finance and Staff, Cy is raised to what Finance gives.
        let first = sign_in_with(&["Finance", "Staff"]);
        assert_eq!(s.clearance("cy"), (levels[2].clone(), vec!["finance".to_string()], None), "{sample}");
        let bearer = format!("Authorization: Bearer {cy_token}\r\n");
        assert_eq!((s.me(&first), s.me(&bearer)), (200, 200));
        let stream = Stream::open(s.port, &first);

        // Back without Finance: lowered to Staff's level, and every other sign-in, his token and his stream are ended.
        let second = sign_in_with(&["Staff"]);
        assert_eq!(s.clearance("cy"), (levels[1].clone(), Vec::new(), None), "{sample}: losing a group didn't lower him");
        assert_eq!(s.me(&first), 401, "{sample}: the older sign-in still works");
        assert_eq!(s.me(&bearer), 401, "{sample}: the token still works");
        assert!(stream.ends_within(Duration::from_secs(3)), "{sample}: the stream stayed open");
        let (status, _, me) = request(s.port, "GET", "/api/me", &second, "");
        assert_eq!(status, 200);
        assert_eq!(serde_json::from_str::<Value>(&me).unwrap()["level"], json!(levels[1]));

        // A group that isn't mapped gives nothing, and gaining one ends nothing.
        let third = sign_in_with(&["Staff", "Everyone"]);
        assert_eq!(s.clearance("cy").0, levels[1]);
        assert_eq!((s.me(&second), s.me(&third)), (200, 200));
    }
}

/// While a change is published, the store has a newer model than the server for a moment. Who someone is says so whole,
/// rather than as a person with a refusal where their model goes, which no screen could be drawn from.
#[test]
fn who_someone_is_isnt_given_without_the_model() {
    for sample in SAMPLES {
        let s = Served::start(sample);
        let (_, cookie) = s.manager();
        assert_eq!(s.me(&cookie), 200);
        s.client()
            .batch_execute("INSERT INTO sepia.model_versions (version, language, model) VALUES ('another', '0.1', '{}'); INSERT INTO sepia.syncs (version) VALUES ('another')")
            .unwrap();
        let (status, _, refused) = request(s.port, "GET", "/api/me", &cookie, "");
        let refused: Value = serde_json::from_str(&refused).unwrap();
        assert_eq!((status, &refused["error"], refused.get("id")), (503, &json!("model_mismatch"), None), "{sample}: {refused}");
        s.client().execute("DELETE FROM sepia.syncs WHERE version = 'another'", &[]).unwrap();
        assert_eq!(s.me(&cookie), 200, "{sample}: the next one is answered");
    }
}
