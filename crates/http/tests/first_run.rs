//! The first admin: a new install's first admin is made with a one-time code from the server's log.
//! The code works once, for an hour, and only while nobody may manage Sepia. A wrong code is refused in the same words
//! every time, and tries wait after five. The code is never in a response, an error, the audit log or the store in
//! plain. Against real Postgres. Needs `docker compose up` in `deploy/`.
//!
//! The model has two compartments, so someone at the top level without both of them isn't an admin, and doesn't stop
//! the first one being made.

use crate::store;
use postgres::{Client, NoTls};
use sepia_engine::first_run::{self, MOST_WRONG, WRONG};
use sepia_engine::live::Live;
use sepia_engine::{Engine, actors, manager};
use sepia_http::http;
use sepia_ontology::{Compiled, Inputs, compile_full};
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::net::TcpStream;

const MODEL: &str = r#"
language: "0.1"
levels: [public, internal, confidential, restricted]
compartments: [finance, people]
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

struct Fixture {
    compiled: Compiled,
    name: String,
    dsn: String,
}

impl Fixture {
    fn new() -> Self {
        let inputs = Inputs { ontology: MODEL.to_string(), bindings: None, connectors: Vec::new() };
        let compiled = compile_full(&inputs).unwrap_or_else(|outcome| panic!("the test model doesn't compile: {:#?}", outcome.errors));
        let (name, dsn) = store::seeded("first_run", &compiled.ontology, "");
        Self { compiled, name, dsn }
    }

    fn client(&self) -> Client {
        Client::connect(&self.dsn, NoTls).unwrap()
    }

    fn engine(&self) -> Engine<'_> {
        Engine::open(&self.compiled, &self.dsn).unwrap()
    }

    fn count(&self, sql: &str) -> i64 {
        self.client().query_one(sql, &[]).unwrap().get(0)
    }

    /// Everything the store holds in Sepia's own tables, as one piece of text.
    fn kept(&self) -> String {
        let mut client = self.client();
        let tables: Vec<String> = client
            .query("SELECT table_name FROM information_schema.tables WHERE table_schema = 'sepia' AND table_type = 'BASE TABLE'", &[])
            .unwrap()
            .iter()
            .map(|row| row.get(0))
            .collect();
        let mut kept = String::new();
        for table in tables {
            for row in client.query(&format!("SELECT t::text FROM sepia.\"{table}\" t"), &[]).unwrap() {
                kept.push_str(&row.get::<_, String>(0));
                kept.push('\n');
            }
        }
        kept
    }

    /// Serves the engine over HTTP on a port of its own, as `sepia-engine http` does.
    fn serve(&self) -> u16 {
        let live: &'static Live = Box::leak(Box::new(Live::new(None, compile_full(&Inputs { ontology: MODEL.to_string(), bindings: None, connectors: Vec::new() }).unwrap())));
        let server: &'static tiny_http::Server = Box::leak(Box::new(tiny_http::Server::http("127.0.0.1:0").unwrap()));
        let port = server.server_addr().to_ip().unwrap().port();
        let dsn = self.dsn.clone();
        std::thread::spawn(move || http::serve(server, live, &dsn, 2, &http::App { dir: None, secure_cookie: false, worker: None, forwarded_for: false }));
        port
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        store::drop(&self.name);
    }
}

/// A request, and the status, headers and body that come back.
fn request(port: u16, method: &str, path: &str, headers: &str, body: &str) -> (u16, String, String) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream.set_read_timeout(Some(std::time::Duration::from_secs(60))).unwrap();
    write!(stream, "{method} {path} HTTP/1.0\r\n{headers}Content-Length: {}\r\n\r\n{body}", body.len()).unwrap();
    let mut reply = String::new();
    stream.read_to_string(&mut reply).unwrap();
    let status = reply.split_whitespace().nth(1).and_then(|s| s.parse().ok()).unwrap_or(0);
    let (head, rest) = reply.split_once("\r\n\r\n").unwrap_or((&reply, ""));
    (status, head.to_string(), rest.to_string())
}

const FROM_SEPIA: &str = "Content-Type: application/json\r\nX-Sepia: 1\r\n";

/// Whether text holds the code, in any of the ways it could be written.
fn holds(text: &str, code: &str) -> bool {
    text.contains(code) || text.contains(&first_run::shown(code)) || text.to_lowercase().contains(&code.to_lowercase())
}

#[test]
fn the_code_works_once_then_never_again() {
    let f = Fixture::new();
    let mut e = f.engine();
    let code = first_run::new_code(&mut e).unwrap().expect("a new install has no admin, so it gets a code");
    assert_eq!(code.len(), 16);
    assert!(first_run::announcement(&code, None).contains(&first_run::shown(&code)));
    // Where Sepia is reached, when it's known, so the log says what to open.
    let at = first_run::announcement(&code, Some("http://localhost:8080"));
    assert!(at.contains("Open http://localhost:8080 in a browser") && at.contains(&first_run::shown(&code)), "{at}");

    // Typed as the log shows it, with its dashes, in lower case.
    let login = first_run::make_admin(&mut e, &first_run::shown(&code).to_lowercase(), "rosa", PASSWORD).unwrap();
    let rosa = e.signed_in(&login).unwrap();
    assert_eq!(rosa.id, "rosa");
    assert!(manager::may_manage(&e, &rosa), "the first admin may manage Sepia");
    // Their password signs them in again.
    assert!(e.sign_in("rosa", PASSWORD, "127.0.0.1").is_ok());

    // The code is spent, and with an admin there, there's no new one either.
    let again = first_run::make_admin(&mut e, &code, "mallory", PASSWORD).unwrap_err();
    assert_eq!(again.code, "already_set_up", "{again:?}");
    assert!(first_run::new_code(&mut e).unwrap().is_none());
    assert!(first_run::renew(&mut e).unwrap().is_none());
    assert!(!first_run::open(&mut e).unwrap());
    assert_eq!(f.count("SELECT count(*) FROM sepia.actors WHERE id = 'mallory'"), 0);
    assert_eq!(f.count("SELECT count(*) FROM sepia.first_admin_codes WHERE used_at IS NOT NULL AND used_by = 'rosa'"), 1);
}

#[test]
fn once_an_admin_exists_making_another_first_admin_is_refused_even_with_a_right_code() {
    let f = Fixture::new();
    let mut e = f.engine();
    let code = first_run::new_code(&mut e).unwrap().unwrap();

    // Someone at the top level without every compartment isn't an admin, so the code still works for now.
    actors::add(&mut f.client(), &f.compiled.ontology, "olga", "person", "restricted", &["finance".to_string()], None).unwrap();
    assert!(first_run::open(&mut e).unwrap());

    // Then an admin is made another way, from the command line.
    let all: Vec<String> = f.compiled.ontology.compartments.clone();
    actors::add(&mut f.client(), &f.compiled.ontology, "ivo", "person", "restricted", &all, None).unwrap();
    assert!(!first_run::open(&mut e).unwrap());
    let refused = first_run::make_admin(&mut e, &code, "mallory", PASSWORD).unwrap_err();
    assert_eq!(refused.code, "already_set_up", "{refused:?}");
    assert!(!holds(&refused.message, &code));
    assert_eq!(f.count("SELECT count(*) FROM sepia.actors WHERE id = 'mallory'"), 0);

    // A wrong code gets the same answer as a right one, so it says nothing about the code, and isn't counted.
    let wrong = first_run::make_admin(&mut e, "AAAA-AAAA-AAAA-AAAA", "mallory", PASSWORD).unwrap_err();
    assert_eq!(wrong.code, "already_set_up");
    assert_eq!(wrong.message, refused.message);
    assert_eq!(f.count("SELECT coalesce(sum(wrong), 0)::bigint FROM sepia.first_admin_codes"), 0);

    // Disabling the only admin opens it again, with a new code: the old one ended when the new one was made.
    f.client().execute("UPDATE sepia.actors SET disabled_at = now() WHERE id = 'ivo'", &[]).unwrap();
    let new = first_run::new_code(&mut e).unwrap().unwrap();
    assert_eq!(first_run::make_admin(&mut e, &code, "rosa", PASSWORD).unwrap_err().code, "wrong_code");
    assert!(first_run::make_admin(&mut e, &new, "rosa", PASSWORD).is_ok());
}

#[test]
fn a_wrong_code_is_refused_and_tries_are_slowed() {
    let f = Fixture::new();
    let mut e = f.engine();
    let code = first_run::new_code(&mut e).unwrap().unwrap();
    // Every wrong code gets the same words, however near it is.
    let near = format!("{}{}", &code[..15], if code.ends_with('A') { 'B' } else { 'A' });
    for (i, wrong) in [near.as_str(), "", "AAAA", "not a code at all", "  "].iter().enumerate() {
        let refused = first_run::make_admin(&mut e, wrong, "mallory", PASSWORD).unwrap_err();
        assert_eq!((refused.code, refused.message.as_str()), ("wrong_code", WRONG), "try {i}");
    }
    assert_eq!(f.count("SELECT wrong::bigint FROM sepia.first_admin_codes"), MOST_WRONG as i64);

    // After five, even the right code waits.
    let waiting = first_run::make_admin(&mut e, &code, "rosa", PASSWORD).unwrap_err();
    assert_eq!(waiting.code, "waiting", "{waiting:?}");
    assert!(!holds(&waiting.message, &code));
    assert_eq!(f.count("SELECT count(*) FROM sepia.actors"), 0);

    // When the wait is over, it works, once.
    f.client().execute("UPDATE sepia.first_admin_codes SET waits_until = now() - interval '1 second'", &[]).unwrap();
    assert!(first_run::make_admin(&mut e, &code, "rosa", PASSWORD).is_ok());
}

#[test]
fn a_code_ends_and_a_new_one_ends_the_old() {
    let f = Fixture::new();
    let mut e = f.engine();
    let first = first_run::new_code(&mut e).unwrap().unwrap();
    // While it works, there's no new one.
    assert!(first_run::renew(&mut e).unwrap().is_none());
    // Once it's ended it's a wrong code like any other, and the server makes a new one.
    f.client().execute("UPDATE sepia.first_admin_codes SET ends_at = now() - interval '1 second'", &[]).unwrap();
    let refused = first_run::make_admin(&mut e, &first, "rosa", PASSWORD).unwrap_err();
    assert_eq!((refused.code, refused.message.as_str()), ("wrong_code", WRONG));
    let second = first_run::renew(&mut e).unwrap().expect("a new code once the last one ended");
    assert_ne!(first, second);
    // A restart makes a new one too, and the one before stops working.
    let third = first_run::new_code(&mut e).unwrap().unwrap();
    assert_eq!(first_run::make_admin(&mut e, &second, "rosa", PASSWORD).unwrap_err().code, "wrong_code");
    assert!(first_run::make_admin(&mut e, &third, "rosa", PASSWORD).is_ok());
}

#[test]
fn the_admins_name_and_password_follow_the_usual_rules_and_a_refusal_keeps_the_code() {
    let f = Fixture::new();
    let mut e = f.engine();
    let code = first_run::new_code(&mut e).unwrap().unwrap();
    let short = first_run::make_admin(&mut e, &code, "rosa", "too-short").unwrap_err();
    assert_eq!(short.code, "not_valid");
    assert!(short.message.contains("12"), "{}", short.message);
    let named = first_run::make_admin(&mut e, &code, "Rosa Admin", PASSWORD).unwrap_err();
    assert_eq!(named.code, "not_valid");
    // Neither used the code or counted as a wrong one.
    assert_eq!(f.count("SELECT count(*) FROM sepia.first_admin_codes WHERE used_at IS NULL AND wrong = 0"), 1);
    assert!(first_run::make_admin(&mut e, &code, "rosa", PASSWORD).is_ok());
}

#[test]
fn two_tries_with_the_right_code_at_once_make_one_admin() {
    let f = Fixture::new();
    let code = first_run::new_code(&mut f.engine()).unwrap().unwrap();
    let made: Vec<Result<String, String>> = std::thread::scope(|scope| {
        let tries: Vec<_> = ["rosa", "ivo"]
            .into_iter()
            .map(|name| {
                let (f, code) = (&f, &code);
                scope.spawn(move || first_run::make_admin(&mut f.engine(), code, name, PASSWORD).map_err(|r| r.code.to_string()))
            })
            .collect();
        tries.into_iter().map(|t| t.join().unwrap()).collect()
    });
    assert_eq!(made.iter().filter(|m| m.is_ok()).count(), 1, "{made:?}");
    assert_eq!(f.count("SELECT count(*) FROM sepia.actors"), 1);
}

#[test]
fn the_code_is_in_no_response_error_audit_row_or_stored_value() {
    let f = Fixture::new();
    let code = first_run::new_code(&mut f.engine()).unwrap().unwrap();
    let port = f.serve();
    let mut said = String::new();
    let mut ask = |method: &str, path: &str, headers: &str, body: Value| -> (u16, Value) {
        let (status, head, body) = request(port, method, path, headers, &if body.is_null() { String::new() } else { body.to_string() });
        said.push_str(&head);
        said.push_str(&body);
        (status, serde_json::from_str(&body).unwrap_or(Value::Null))
    };

    // The sign-in screen is told the first admin can be made, and nothing else.
    let (status, open) = ask("GET", "/api/first-run", "", Value::Null);
    assert_eq!((status, open), (200, json!({ "first_admin": true, "setup": false })));

    // Only from Sepia's own screens.
    let (status, _) = ask("POST", "/api/first-run", "Content-Type: application/json\r\n", json!({ "code": code, "name": "rosa", "password": PASSWORD }));
    assert_eq!(status, 403);

    // A wrong code, then the right one.
    let (status, wrong) = ask("POST", "/api/first-run", FROM_SEPIA, json!({ "code": "AAAA-AAAA-AAAA-AAAA", "name": "rosa", "password": PASSWORD }));
    assert_eq!(status, 401);
    assert_eq!(wrong, json!({ "error": "wrong_code", "message": WRONG }));
    let (status, made) = ask("POST", "/api/first-run", FROM_SEPIA, json!({ "code": first_run::shown(&code), "name": "rosa", "password": PASSWORD }));
    assert_eq!(status, 200, "{made}");
    assert_eq!(made, json!({ "signed_in": "rosa" }));
    let (head_status, head, _) = request(port, "POST", "/api/sign-in", FROM_SEPIA, &json!({ "name": "rosa", "password": PASSWORD }).to_string());
    assert_eq!(head_status, 200, "the first admin signs in with their password: {head}");

    // Then it's closed, whatever code is given.
    let (status, open) = ask("GET", "/api/first-run", "", Value::Null);
    assert_eq!((status, open), (200, json!({ "first_admin": false, "setup": false })));
    let (status, again) = ask("POST", "/api/first-run", FROM_SEPIA, json!({ "code": code, "name": "mallory", "password": PASSWORD }));
    assert_eq!(status, 409);
    assert_eq!(again["error"], "already_set_up");

    assert!(!holds(&said, &code), "a response held the code: {said}");
    let kept = f.kept();
    assert!(!holds(&kept, &code), "the store holds the code in plain");
    assert!(!kept.contains(PASSWORD), "the store holds the password in plain");
    // Every try is on the record, with the name it gave and how it went.
    let mut client = f.client();
    let tries: Vec<(String, String, Value)> = client
        .query("SELECT actor_id, outcome, args FROM sepia.audit WHERE tool = 'first_admin' ORDER BY id", &[])
        .unwrap()
        .iter()
        .map(|row| (row.get(0), row.get(1), row.get(2)))
        .collect();
    assert_eq!(
        tries,
        vec![
            ("anonymous".to_string(), "wrong_code".to_string(), json!({ "name": "rosa" })),
            ("rosa".to_string(), "ok".to_string(), json!({ "name": "rosa" })),
            ("anonymous".to_string(), "already_set_up".to_string(), json!({ "name": "mallory" })),
        ]
    );
}

/// An empty workspace, as `sepia-engine http` starts one in a folder that isn't there: its model, its store from
/// nothing, and the server, with the code it printed.
struct Empty {
    dir: std::path::PathBuf,
    compiled: &'static Compiled,
    name: String,
    dsn: String,
    code: String,
    port: u16,
}

impl Empty {
    fn start() -> Self {
        let (name, dsn) = store::empty("first_run");
        let dir = std::env::temp_dir().join(format!("{name}-model"));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(sepia_engine::live::start_empty(&dir).unwrap(), "a missing folder starts an empty workspace");
        let compiled: &'static Compiled = Box::leak(Box::new(sepia_engine::live::load(&dir).unwrap()));
        // Brought up to date from nothing, as the server does before it answers.
        let code = first_run::new_code(&mut Engine::open(compiled, &dsn).unwrap()).unwrap().expect("an empty workspace has no admin, so it gets a code");
        let live: &'static Live = Box::leak(Box::new(Live::new(Some(dir.clone()), sepia_engine::live::load(&dir).unwrap())));
        let server: &'static tiny_http::Server = Box::leak(Box::new(tiny_http::Server::http("127.0.0.1:0").unwrap()));
        let port = server.server_addr().to_ip().unwrap().port();
        let served = dsn.clone();
        std::thread::spawn(move || http::serve(server, live, &served, 2, &http::App { dir: None, secure_cookie: false, worker: None, forwarded_for: false }));
        Self { dir, compiled, name, dsn, code, port }
    }

    fn count(&self, sql: &str) -> i64 {
        Client::connect(&self.dsn, NoTls).unwrap().query_one(sql, &[]).unwrap().get(0)
    }
}

impl Drop for Empty {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
        store::drop(&self.name);
    }
}

/// The login cookie a reply sets, as the browser would send it back.
fn login_from(head: &str) -> String {
    let line = head.lines().find(|l| l.to_lowercase().starts_with("set-cookie: sepia_login=")).unwrap_or_else(|| panic!("no login cookie in {head}"));
    format!("Cookie: {}\r\n", line["set-cookie: ".len()..].split(';').next().unwrap())
}

#[test]
fn an_empty_workspace_starts_with_no_terminal_step_and_its_first_admin_is_made_in_the_browser() {
    let w = Empty::start();
    // The folder has an empty model: no types, and the levels a model from nothing is drafted with.
    assert!(w.dir.join("ontology.yaml").is_file());
    assert!(sepia_engine::live::is_empty(w.compiled));
    assert_eq!(w.compiled.ontology.levels, ["public", "internal", "confidential", "restricted"]);
    assert!(w.compiled.bindings.is_none());
    // Starting again keeps the model the folder has, whatever it is.
    std::fs::write(w.dir.join("ontology.yaml"), MODEL).unwrap();
    assert!(!sepia_engine::live::start_empty(&w.dir).unwrap());
    assert_eq!(std::fs::read_to_string(w.dir.join("ontology.yaml")).unwrap(), MODEL);
    // And a folder that holds something else is left alone, so pointing at the wrong one changes nothing.
    let other = std::env::temp_dir().join(format!("{}-other", w.name));
    std::fs::create_dir_all(&other).unwrap();
    std::fs::write(other.join("notes.txt"), "not a model").unwrap();
    assert!(!sepia_engine::live::start_empty(&other).unwrap());
    assert!(!other.join("ontology.yaml").exists());
    assert!(sepia_engine::live::load(&other).is_err());
    let _ = std::fs::remove_dir_all(&other);

    // The browser is told the first admin can be made, in the guided setup's frame since the workspace is new, and makes
    // them with the code from the log.
    let (status, _, open) = request(w.port, "GET", "/api/first-run", "", "");
    assert_eq!((status, serde_json::from_str::<Value>(&open).unwrap()), (200, json!({ "first_admin": true, "setup": true })));
    let made = json!({ "code": first_run::shown(&w.code), "name": "rosa", "password": PASSWORD }).to_string();
    let (status, head, body) = request(w.port, "POST", "/api/first-run", FROM_SEPIA, &made);
    assert_eq!(status, 200, "{body}");
    let rosa = login_from(&head);

    // They're signed in, may manage the empty workspace, and its screens answer with nothing in them.
    let (status, _, me) = request(w.port, "GET", "/api/me", &rosa, "");
    assert_eq!(status, 200, "{me}");
    let me: Value = serde_json::from_str(&me).unwrap();
    assert_eq!(me["id"], "rosa");
    assert_eq!(me["may_manage"], true, "the first admin may manage an empty workspace: {me}");
    // The store was never synced, and with no types there's nothing it could hold at the wrong level, so reads answer.
    let (_, _, found) = request(w.port, "POST", "/tools/search", &format!("{FROM_SEPIA}{rosa}"), &json!({ "query": "anything" }).to_string());
    let found: Value = serde_json::from_str(&found).unwrap();
    assert!(found.get("error").is_none(), "{found}");
    let (status, _, settings) = request(w.port, "GET", "/api/settings", &rosa, "");
    assert_eq!(status, 200, "{settings}");

    // The code is spent, and there's no first admin to make now.
    let (status, _, open) = request(w.port, "GET", "/api/first-run", "", "");
    assert_eq!((status, serde_json::from_str::<Value>(&open).unwrap()), (200, json!({ "first_admin": false, "setup": false })));
    assert!(first_run::new_code(&mut Engine::open(w.compiled, &w.dsn).unwrap()).unwrap().is_none());
    assert_eq!(w.count("SELECT count(*) FROM sepia.actors"), 1);
}

#[test]
fn before_its_first_admin_an_empty_workspace_lets_nothing_be_read() {
    let w = Empty::start();
    let mut said = String::new();
    // Every read a screen makes, with no account, a made-up cookie and a made-up token.
    let reads = [
        ("GET", "/api/me"),
        ("GET", "/api/settings"),
        ("GET", "/api/setups"),
        ("GET", "/api/manager/ontology"),
        ("GET", "/api/manager/pipeline"),
        ("GET", "/api/dashboards"),
        ("GET", "/api/views"),
        ("GET", "/api/agents"),
        ("GET", "/api/ai/endpoints"),
        ("GET", "/api/studio"),
        ("GET", "/api/evals"),
        ("GET", "/api/no-such-route"),
        ("POST", "/tools/home"),
        ("POST", "/tools/search_objects"),
        ("POST", "/tools/describe_ontology"),
        ("POST", "/api/manager/onboardings"),
        ("POST", "/api/manager/sources/login"),
    ];
    for who in ["", "Cookie: sepia_login=made-up\r\n", "Authorization: Bearer made-up\r\n"] {
        for (method, path) in reads {
            let headers = format!("{FROM_SEPIA}{who}");
            let (status, head, body) = request(w.port, method, path, &headers, "{}");
            said.push_str(&head);
            said.push_str(&body);
            assert_eq!(status, 401, "{method} {path} as `{}` answered {body}", who.trim());
            assert_eq!(serde_json::from_str::<Value>(&body).unwrap()["error"], "not_authorised", "{method} {path}: {body}");
        }
    }
    // Nobody can sign in, since there's nobody, and the sign-in screen is offered only the password.
    let (status, _, body) = request(w.port, "POST", "/api/sign-in", FROM_SEPIA, &json!({ "name": "rosa", "password": PASSWORD }).to_string());
    said.push_str(&body);
    assert_eq!(status, 401, "{body}");
    let (status, _, body) = request(w.port, "GET", "/api/embed/made-up", "", "");
    said.push_str(&body);
    assert_ne!(status, 200, "{body}");
    // Nothing was made, and the code is in no answer.
    assert_eq!(w.count("SELECT count(*) FROM sepia.actors"), 0);
    assert!(!holds(&said, &w.code), "a response held the code: {said}");
    // The first admin can still be made after all that, since none of it was a wrong code.
    assert_eq!(w.count("SELECT coalesce(sum(wrong), 0)::bigint FROM sepia.first_admin_codes"), 0);
    let made = json!({ "code": w.code, "name": "rosa", "password": PASSWORD }).to_string();
    assert_eq!(request(w.port, "POST", "/api/first-run", FROM_SEPIA, &made).0, 200);
}

#[test]
fn the_first_model_over_an_empty_workspace_keeps_its_admins_cleared_for_everything() {
    let w = Empty::start();
    let mut e = Engine::open(w.compiled, &w.dsn).unwrap();
    let login = first_run::make_admin(&mut e, &w.code, "rosa", PASSWORD).unwrap();
    let rosa = e.signed_in(&login).unwrap();
    // Someone below the top, and an admin from elsewhere who's disabled, get nothing.
    actors::add(&mut Client::connect(&w.dsn, NoTls).unwrap(), &w.compiled.ontology, "ida", "person", "internal", &[], None).unwrap();
    actors::add(&mut Client::connect(&w.dsn, NoTls).unwrap(), &w.compiled.ontology, "olga", "person", "restricted", &[], None).unwrap();
    Client::connect(&w.dsn, NoTls).unwrap().execute("UPDATE sepia.actors SET disabled_at = now() WHERE id = 'olga'", &[]).unwrap();
    let ida = actors::current(&mut e.client, &w.compiled.ontology, "ida").unwrap();

    // The first model is published, with two compartments the empty workspace didn't have.
    std::fs::write(w.dir.join("ontology.yaml"), MODEL).unwrap();
    // Only an admin's publish clears anyone.
    assert!(manager::keep_admins_cleared(&mut e, &ida, &w.dir).is_empty());
    assert_eq!(manager::keep_admins_cleared(&mut e, &rosa, &w.dir), vec!["rosa".to_string()]);
    let first = sepia_engine::live::load(&w.dir).unwrap();
    let mut after = Engine::open(&first, &w.dsn).unwrap();
    let rosa = after.signed_in(&login).unwrap();
    assert!(manager::may_manage(&after, &rosa), "the first admin may still manage Sepia with the first model");
    assert!(!first_run::open(&mut after).unwrap());
    assert_eq!(w.count("SELECT count(*) FROM sepia.actors WHERE compartments <> '{}' AND id <> 'rosa'"), 0);
    assert_eq!(w.count("SELECT count(*) FROM sepia.audit WHERE tool = 'first_model.clear_admins' AND actor_id = 'rosa'"), 1);
    // With a model live, nothing more is given, whatever the next one has.
    assert!(manager::keep_admins_cleared(&mut after, &rosa, &w.dir).is_empty());
}

#[test]
fn an_empty_model_over_a_store_another_model_loaded_reads_nothing() {
    let w = Empty::start();
    let mut e = Engine::open(w.compiled, &w.dsn).unwrap();
    let login = first_run::make_admin(&mut e, &w.code, "rosa", PASSWORD).unwrap();
    let rosa = e.signed_in(&login).unwrap();
    assert!(e.call(&rosa, "search", &json!({ "query": "anything" })).get("error").is_none());
    // Once the store was loaded with another model, an empty one is a model like any other that doesn't match it.
    e.client
        .batch_execute("INSERT INTO sepia.model_versions (version, language, model) VALUES ('another', '0.1', '{}'); INSERT INTO sepia.syncs (version) VALUES ('another');")
        .unwrap();
    let refused = e.call(&rosa, "search", &json!({ "query": "anything" }));
    assert_eq!(refused["error"], "model_mismatch", "{refused}");
}
