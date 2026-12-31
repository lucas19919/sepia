//! The audit log an auditor can check: its hash chain, `audit verify`, an admin's NDJSON export, and the sink that
//! sends it to a SIEM. Tampering is done as the store's owner with the append-only trigger off, as an attacker with
//! that login could.

use crate::store;
use postgres::{Client, NoTls};
use sepia_engine::audit::{self, Break};
use sepia_engine::live::Live;
use sepia_chat::setups;
use sepia_engine::{Actor, Engine, actors};
use sepia_http::http;
use sepia_gateway::sealed;
use sepia_ontology::{Compiled, Inputs, compile_full};
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Once};
use std::time::Duration;

/// Two models that know nothing of each other's business, so the chain is checked on both.
const LEDGER: &str = r#"
language: "0.1"
levels: [public, internal, confidential]
compartments: [finance]
object_types:
  Invoice:
    meaning: "A bill we sent."
    title: number
    properties:
      number: { type: string, required: true, meaning: "Its number." }
    security:
      read: { level: internal }
"#;

const FLEET: &str = r#"
language: "0.1"
levels: [open, crew, command]
compartments: []
object_types:
  Vessel:
    meaning: "A ship we run."
    title: name
    properties:
      name: { type: string, required: true, meaning: "Its name." }
    security:
      read: { level: crew }
"#;

const DATA: &str = r#"
INSERT INTO sepia.model_versions (version, language, model) VALUES ('{version}', '0.1', '{}');
INSERT INTO sepia.syncs (version) VALUES ('{version}');
"#;

/// The same key the sources and setups suites seal with, since the variable is the whole process's.
const TEST_KEY: &str = "5e9a5e9a5e9a5e9a5e9a5e9a5e9a5e9a5e9a5e9a5e9a5e9a5e9a5e9a5e9a5e9a";
const TOKEN: &str = "siem-good-hunter2siem";
const PASSWORD: &str = "a-long-enough-password";
const FROM_SEPIA: &str = "Content-Type: application/json\r\nX-Sepia: 1\r\n";

static ENV: Once = Once::new();

struct Fixture {
    model: &'static str,
    compiled: &'static Compiled,
    name: String,
    dsn: String,
}

impl Fixture {
    fn new(model: &'static str) -> Self {
        ENV.call_once(|| unsafe {
            std::env::set_var(sealed::KEY_ENV, TEST_KEY);
            std::env::set_var("SEPIA_ALLOW_LOCAL_SERVICES", "1");
        });
        let compiled: &'static Compiled = Box::leak(Box::new(compile(model)));
        let (name, dsn) = store::seeded("audit", &compiled.ontology, &DATA.replace("{version}", &compiled.version));
        Fixture { model, compiled, name, dsn }
    }

    fn client(&self) -> Client {
        Client::connect(&self.dsn, NoTls).unwrap()
    }

    fn engine(&self) -> Engine<'static> {
        Engine::open(self.compiled, &self.dsn).unwrap()
    }

    fn person(&self, e: &mut Engine<'_>, id: &str, level: &str, compartments: &[&str]) -> Actor {
        let compartments: Vec<String> = compartments.iter().map(|c| c.to_string()).collect();
        let token = actors::add(&mut self.client(), &self.compiled.ontology, id, "person", level, &compartments, None).unwrap();
        e.authenticate(&token).unwrap()
    }

    /// Someone cleared for everything the model has, who may manage.
    fn manager(&self, e: &mut Engine<'_>) -> Actor {
        let top = self.compiled.ontology.levels.last().unwrap().clone();
        let all: Vec<&str> = self.compiled.ontology.compartments.iter().map(String::as_str).collect();
        self.person(e, "dana", &top, &all)
    }

    /// Writes a few lines on the log, as Sepia's own screens and calls do.
    fn some_entries(&self, e: &mut Engine<'_>, who: &Actor, n: usize) {
        for _ in 0..n {
            let read = setups::read(e, who);
            assert!(read.get("chats").is_some() || read["error"] == "not_a_manager", "{read}");
        }
    }

    fn verify(&self) -> audit::Verified {
        audit::verify(&mut self.client()).unwrap()
    }

    fn seal(&self) -> u64 {
        audit::seal_pending(&mut self.client()).unwrap()
    }

    /// Runs one statement as the store's owner, with the log's append-only trigger off for it alone.
    fn tamper(&self, sql: &str) {
        let mut client = self.client();
        client.batch_execute(&format!("BEGIN; ALTER TABLE sepia.audit DISABLE TRIGGER audit_append_only; {sql}; ALTER TABLE sepia.audit ENABLE TRIGGER audit_append_only; COMMIT")).unwrap();
        assert!(client.batch_execute("UPDATE sepia.audit SET actor_id = 'nobody'").is_err(), "the trigger is on again");
    }

    fn chained_ids(&self) -> Vec<i64> {
        self.client().query("SELECT id FROM sepia.audit WHERE entry_hash IS NOT NULL ORDER BY id", &[]).unwrap().iter().map(|r| r.get(0)).collect()
    }
}

fn compile(model: &str) -> Compiled {
    compile_full(&Inputs { ontology: model.to_string(), bindings: None, connectors: Vec::new() }).unwrap()
}

impl Drop for Fixture {
    fn drop(&mut self) {
        store::drop(&self.name);
    }
}

#[test]
fn the_chain_holds_on_a_clean_log_on_two_models() {
    for model in [LEDGER, FLEET] {
        let f = Fixture::new(model);
        // A line written before the chain began, as every line before migration 51 was, stays unchained and isn't a break.
        f.client()
            .execute("INSERT INTO sepia.audit (actor_id, level, compartments, model_version, tool, args, outcome, records, withheld, millis) VALUES ('old', 0, '{}', 'v', 'read', '{}', 'ok', '{}', '{}', 0)", &[])
            .unwrap();
        let mut e = f.engine();
        let dana = f.manager(&mut e);
        f.some_entries(&mut e, &dana, 3);
        // Writers at once, each on its own connection, are chained one at a time and in the order of their ids.
        let threads: Vec<_> = (0..4)
            .map(|i| {
                let (compiled, dsn) = (f.compiled, f.dsn.clone());
                let who = dana.clone();
                std::thread::spawn(move || {
                    let mut e = Engine::open(compiled, &dsn).unwrap();
                    for n in 0..15 {
                        let entry = audit::Entry { actor_id: &who.id, level: 1, model_version: "v", tool: "test.write", args: &json!({ "thread": i, "n": n, "nested": { "b": 1.5, "a": [null, "é"] } }), outcome: "ok", ..Default::default() };
                        e.audit(&entry).unwrap();
                    }
                })
            })
            .collect();
        for t in threads {
            t.join().unwrap();
        }
        f.seal();
        let found = f.verify();
        assert!(found.holds(), "{:?}", found.breaks);
        assert_eq!(found.before_chain, 1);
        assert_eq!(found.unsealed, 0);
        assert_eq!(found.chained, f.chained_ids().len() as u64);
        assert!(found.chained >= 63, "{}", found.chained);
        // Every seal's prev_hash is the one before's chain_hash, in strict seq order.
        let rows = f.client().query("SELECT prev_hash, chain_hash FROM sepia.audit_seals ORDER BY seq", &[]).unwrap();
        assert_eq!(rows[0].get::<_, String>(0), audit::GENESIS);
        for pair in rows.windows(2) {
            assert_eq!(pair[1].get::<_, String>(0), pair[0].get::<_, String>(1));
        }
    }
}

/// Lock-free inserts never block on `sepia.audit_chain` when another transaction holds an open audit insert,
/// and one that commits late is still sealed, and sent to a SIEM, after the ones that overtook it.
#[test]
fn concurrent_inserts_never_block_on_chain_and_out_of_order_commits_seal_cleanly() {
    let f = Fixture::new(LEDGER);
    let mut slow = f.client();
    let mut slow_txn = slow.transaction().unwrap();
    let slow_entry = audit::Entry { actor_id: "dana", level: 1, model_version: "v", tool: "test.slow", outcome: "ok", ..Default::default() };
    let slow_id = audit::append(&mut slow_txn, &slow_entry).unwrap();

    // While `slow_txn` is still uncommitted, another connection inserts and commits immediately with zero lock wait.
    let mut fast = f.client();
    fast.batch_execute("SET lock_timeout = '200ms'").unwrap();
    let fast_entry = audit::Entry { actor_id: "dana", level: 1, model_version: "v", tool: "test.fast", outcome: "ok", ..Default::default() };
    let fast_id = audit::write(&mut fast, &fast_entry).unwrap();
    assert!(fast_id > slow_id);

    // Sealing while `slow_txn` is still open never races or breaks the chain.
    f.seal();
    assert!(f.verify().holds(), "{:?}", f.verify().breaks);

    // Once `slow_txn` commits, sealing picks it up however long ago the one after it was sealed.
    f.client().batch_execute("ALTER TABLE sepia.audit_seals DISABLE TRIGGER USER; UPDATE sepia.audit_seals SET sealed_at = now() - interval '1 day'; ALTER TABLE sepia.audit_seals ENABLE TRIGGER USER;").unwrap();
    slow_txn.commit().unwrap();
    f.seal();
    let verified = f.verify();
    assert!(verified.holds(), "{:?}", verified.breaks);
    assert_eq!(verified.unsealed, 0);
    assert_eq!(verified.chained, 2);
}

/// The store hashes an entry as it's written, and the check hashes it again from what was kept, so both must see the same
/// bytes, whatever the entry says. Nothing in it is ever read as SQL.
#[test]
fn an_entry_is_kept_and_hashed_as_it_was_said_whatever_it_says() {
    let f = Fixture::new(LEDGER);
    let mut client = f.client();
    let awkward = ["", " ", "'; DROP TABLE sepia.audit; --", "\\x00 \\' \"quoted\" $1 {0}", "two\nlines\tand a tab", "Grüße 🦑", "null", "{a,b}", "4:abcd\n"];
    let lists: Vec<String> = awkward.iter().map(|s| s.to_string()).collect();
    for said in awkward {
        let args = json!({ said: [said, null, true, 1.5, -0.25, 12345678901234567u64, { "z": said, "a": [] }] });
        for (via, through, disclosed) in [(None, None, None), (Some(said), Some(said), Some(json!({ "rows": 3, "said": said }))), (None, Some(said), Some(Value::Null))] {
            let entry = audit::Entry { actor_id: said, level: 2, compartments: &lists, model_version: said, tool: said, args: &args, outcome: said, records: &lists, withheld: &lists, millis: 7, via, through, disclosed: disclosed.as_ref() };
            let id = audit::write(&mut client, &entry).unwrap();
            let row = client
                .query_one("SELECT actor_id, compartments, tool, args, records, withheld, via, through, disclosed, (extract(epoch FROM at) * 1000000)::bigint, entry_hash FROM sepia.audit WHERE id = $1", &[&id])
                .unwrap();
            assert_eq!((row.get::<_, &str>(0), row.get::<_, &str>(2)), (said, said));
            assert_eq!((row.get::<_, Vec<String>>(1), row.get::<_, Vec<String>>(4), row.get::<_, Vec<String>>(5)), (lists.clone(), lists.clone(), lists.clone()));
            assert_eq!((row.get::<_, Value>(3), row.get::<_, Option<Value>>(8)), (args.clone(), disclosed.clone()));
            assert_eq!((row.get::<_, Option<&str>>(6), row.get::<_, Option<&str>>(7)), (via, through));
            assert_eq!(row.get::<_, String>(10), audit::entry_hash(id, row.get(9), &entry), "{said:?}");
        }
    }
    f.seal();
    assert!(f.verify().holds(), "{:?}", f.verify().breaks);
    // One the store can't keep isn't written, and the connection still works for the next.
    let args = json!({ "nul": "\u{0}" });
    assert!(audit::write(&mut client, &audit::Entry { actor_id: "dana", tool: "test.write", args: &args, outcome: "ok", ..Default::default() }).is_err());
    // A head that was deleted is put back from the last seal, so the chain goes on.
    client.batch_execute("DELETE FROM sepia.audit_chain").unwrap();
    audit::write(&mut client, &audit::Entry { actor_id: "dana", tool: "test.write", outcome: "ok", ..Default::default() }).unwrap();
    f.seal();
    assert!(f.verify().holds(), "{:?}", f.verify().breaks);
}

#[test]
fn verify_names_the_entry_that_was_changed() {
    let f = Fixture::new(LEDGER);
    let mut e = f.engine();
    let dana = f.manager(&mut e);
    f.some_entries(&mut e, &dana, 6);
    f.seal();
    let ids = f.chained_ids();
    let target = ids[3];
    f.tamper(&format!("UPDATE sepia.audit SET outcome = 'refused' WHERE id = {target}"));
    let found = f.verify();
    assert_eq!(found.breaks.first(), Some(&Break::Changed { id: target }), "{:?}", found.breaks);
    assert_eq!(found.breaks.len(), 1, "only the changed entry: {:?}", found.breaks);
    // Changed and hashed again, the entry matches itself but the one after no longer follows it.
    let next = ids[4];
    f.tamper(&format!("UPDATE sepia.audit SET args = '{{\"by\": \"hand\"}}' WHERE id = {next}"));
    let found = f.verify();
    assert_eq!(found.breaks, vec![Break::Changed { id: target }, Break::Changed { id: next }]);
}

#[test]
fn verify_names_where_an_entry_is_missing() {
    let f = Fixture::new(FLEET);
    let mut e = f.engine();
    let dana = f.manager(&mut e);
    f.some_entries(&mut e, &dana, 6);
    f.seal();
    let ids = f.chained_ids();
    f.tamper(&format!("DELETE FROM sepia.audit WHERE id = {}", ids[2]));
    let found = f.verify();
    assert_eq!(found.breaks, vec![Break::Missing { after: Some(ids[1]), before: ids[3] }]);
    assert!(found.breaks[0].line().contains(&format!("between #{} and #{}", ids[1], ids[3])), "{}", found.breaks[0].line());

    // The first entry chained, and the last, are missed too.
    let f = Fixture::new(LEDGER);
    let mut e = f.engine();
    let dana = f.manager(&mut e);
    f.some_entries(&mut e, &dana, 4);
    f.seal();
    let ids = f.chained_ids();
    let last = *ids.last().unwrap();
    f.tamper(&format!("DELETE FROM sepia.audit WHERE id = {}", ids[0]));
    f.tamper(&format!("DELETE FROM sepia.audit WHERE id = {last}"));
    let found = f.verify();
    assert_eq!(found.breaks, vec![Break::Missing { after: None, before: ids[1] }, Break::CutOff { last: Some(ids[ids.len() - 2]), head: last }]);

    // A line slipped in around Sepia, without a hash, is named.
    f.client()
        .execute("INSERT INTO sepia.audit (actor_id, level, compartments, model_version, tool, args, outcome, records, withheld, millis) VALUES ('mallory', 0, '{}', 'v', 'read', '{}', 'ok', '{}', '{}', 0)", &[])
        .unwrap();
    let slipped: i64 = f.client().query_one("SELECT max(id) FROM sepia.audit", &[]).unwrap().get(0);
    assert!(f.verify().breaks.contains(&Break::Unchained { id: slipped }));
}

#[test]
fn audit_verify_on_the_command_line_exits_non_zero_on_a_break() {
    let f = Fixture::new(LEDGER);
    let mut e = f.engine();
    let dana = f.manager(&mut e);
    f.some_entries(&mut e, &dana, 3);
    let run = || std::process::Command::new(env!("CARGO_BIN_EXE_sepia-engine")).args(["audit", "verify", "--store", &f.dsn]).env_remove("SEPIA_STORE").output().unwrap();
    let clean = run();
    let said = String::from_utf8_lossy(&clean.stdout).to_string();
    assert!(clean.status.success(), "{said}{}", String::from_utf8_lossy(&clean.stderr));
    assert!(said.contains("chain holds"), "{said}");
    let target = f.chained_ids()[1];
    f.tamper(&format!("UPDATE sepia.audit SET actor_id = 'someone-else' WHERE id = {target}"));
    let broken = run();
    let said = String::from_utf8_lossy(&broken.stdout).to_string();
    assert_eq!(broken.status.code(), Some(1), "{said}");
    assert!(said.contains(&format!("Entry #{target} was changed")), "{said}");
}

// Out of Sepia, over HTTP

/// Sepia's HTTP server on the fixture's store.
struct Served {
    port: u16,
    stop: &'static AtomicBool,
}

impl Served {
    fn start(f: &Fixture) -> Self {
        let live: &'static Live = Box::leak(Box::new(Live::new(None, compile(f.model))));
        let server: &'static sepia_http::http::HttpServer = Box::leak(Box::new(sepia_http::http::HttpServer::bind("127.0.0.1:0").unwrap()));
        let port = server.server_addr().port();
        let stop: &'static AtomicBool = Box::leak(Box::new(AtomicBool::new(false)));
        let served = f.dsn.clone();
        std::thread::spawn(move || {
            http::serve_until(server, live, &served, 2, &http::App { dir: None, secure_cookie: false, worker: None, forwarded_for: false }, stop);
        });
        Served { port, stop }
    }

    /// Adds a person with a password and signs them in, giving their cookie.
    fn sign_in(&self, f: &Fixture, name: &str, level: &str, compartments: &[&str]) -> String {
        let compartments: Vec<String> = compartments.iter().map(|c| c.to_string()).collect();
        actors::add(&mut f.client(), &f.compiled.ontology, name, "person", level, &compartments, None).unwrap();
        actors::set_password(&mut f.client(), name, PASSWORD).unwrap();
        let (status, head, body) = request(self.port, "POST", "/api/sign-in", FROM_SEPIA, &json!({ "name": name, "password": PASSWORD }).to_string());
        assert_eq!(status, 200, "{body}");
        let line = head.lines().find(|l| l.to_lowercase().starts_with("set-cookie: sepia_login=")).unwrap_or_else(|| panic!("no login cookie in {head}"));
        format!("Cookie: {}\r\n", line["set-cookie: ".len()..].split(';').next().unwrap())
    }
}

impl Drop for Served {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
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

#[test]
fn only_an_admin_exports_the_log_and_the_export_is_on_it() {
    let f = Fixture::new(LEDGER);
    let served = Served::start(&f);
    let dana = served.sign_in(&f, "dana", "confidential", &["finance"]);
    // Cleared for every level but not every compartment, so not someone who may manage.
    let lena = served.sign_in(&f, "lena", "confidential", &[]);
    let (status, _, body) = request(served.port, "GET", "/api/audit/export", &lena, "");
    assert_eq!(status, 403, "{body}");
    assert!(!body.contains("sign-in"), "a refusal holds no entry: {body}");
    let (status, head, body) = request(served.port, "GET", "/api/audit/export?from=2000-01-01", &dana, "");
    assert_eq!(status, 200, "{body}");
    assert!(head.to_lowercase().contains("content-type: application/x-ndjson"), "{head}");
    let lines: Vec<Value> = body.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert!(lines.iter().any(|l| l["tool"] == "audit.export" && l["actor"] == "lena" && l["outcome"] == "refused"), "lena's try is on the log");
    let own = lines.last().unwrap();
    assert_eq!((own["tool"].as_str(), own["actor"].as_str(), own["outcome"].as_str()), (Some("audit.export"), Some("dana"), Some("ok")), "the export is on the log before it's read");
    assert_eq!(own["entry_hash"].as_str().map(str::len), Some(64));
    let ids: Vec<i64> = lines.iter().map(|l| l["id"].as_i64().unwrap()).collect();
    assert!(ids.windows(2).all(|w| w[0] < w[1]));
    // A range in the future holds nothing, and one Sepia can't read is refused.
    let (status, _, body) = request(served.port, "GET", "/api/audit/export?from=2999-01-01", &dana, "");
    assert_eq!((status, body.as_str()), (200, ""));
    let (status, _, body) = request(served.port, "GET", "/api/audit/export?to=yesterday-ish", &dana, "");
    assert_eq!(status, 400, "{body}");
    assert!(body.contains("bad_range"), "{body}");
}

/// A fake SIEM on this machine: what it was sent, and the status it answers with.
struct Siem {
    url: String,
    got: Arc<Mutex<Vec<(String, String)>>>,
    status: Arc<Mutex<u16>>,
}

impl Siem {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://127.0.0.1:{}/collect?stream=sepia", listener.local_addr().unwrap().port());
        let (got, status) = (Arc::new(Mutex::new(Vec::new())), Arc::new(Mutex::new(200u16)));
        let (seen, answer) = (got.clone(), status.clone());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                let mut raw = Vec::new();
                let mut buf = [0u8; 65536];
                loop {
                    let n = stream.read(&mut buf).unwrap_or(0);
                    if n == 0 {
                        break;
                    }
                    raw.extend_from_slice(&buf[..n]);
                    let text = String::from_utf8_lossy(&raw).to_string();
                    if let Some((head, body)) = text.split_once("\r\n\r\n") {
                        let length: usize = head.lines().find_map(|l| l.to_lowercase().strip_prefix("content-length: ").map(|v| v.trim().parse().unwrap_or(0))).unwrap_or(0);
                        if body.len() >= length {
                            seen.lock().unwrap().push((head.to_string(), body.to_string()));
                            break;
                        }
                    }
                }
                let code = *answer.lock().unwrap();
                let _ = write!(stream, "HTTP/1.1 {code} X\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            }
        });
        Siem { url, got, status }
    }

    fn got(&self) -> Vec<(String, String)> {
        self.got.lock().unwrap().clone()
    }
}

fn kept(f: &Fixture) -> String {
    let mut all = String::new();
    for query in ["SELECT to_jsonb(s)::text FROM sepia.settings s", "SELECT to_jsonb(a)::text FROM sepia.audit a", "SELECT to_jsonb(k)::text FROM sepia.audit_sink k"] {
        for row in f.client().query(query, &[]).unwrap() {
            all.push_str(&row.get::<_, String>(0));
        }
    }
    all
}

#[test]
fn only_an_admin_sets_up_the_sink_and_never_to_a_metadata_address() {
    let f = Fixture::new(LEDGER);
    let served = Served::start(&f);
    let dana = served.sign_in(&f, "dana", "confidential", &["finance"]);
    let lena = served.sign_in(&f, "lena", "internal", &["finance"]);
    let siem = Siem::start();
    let turn_on = |who: &str, url: &str| {
        let body = json!({ "do": "turn_on", "setup": "siem", "fields": { "url": url, "auth": "bearer", "token": TOKEN } });
        request(served.port, "POST", "/api/setups", &format!("{FROM_SEPIA}{who}"), &body.to_string())
    };
    // Someone who may not manage can't read or change the sink.
    // Reading the evaluations is on the log too, as every read is.
    assert_eq!(request(served.port, "GET", "/api/evals", &lena, "").0, 200);
    let read: i64 = f.client().query_one("SELECT count(*) FROM sepia.audit WHERE tool = 'evals' AND actor_id = 'lena' AND outcome = 'ok'", &[]).unwrap().get(0);
    assert_eq!(read, 1);
    let (status, _, body) = request(served.port, "GET", "/api/setups", &lena, "");
    assert_eq!(status, 403, "{body}");
    let (status, _, body) = turn_on(&lena, &siem.url);
    assert_eq!(status, 403, "{body}");
    assert!(siem.got().is_empty(), "nothing was sent for her");
    // A cloud's metadata service is refused, however it's named, and nothing is sent or kept.
    for url in ["https://169.254.169.254/latest/meta-data", "https://metadata.google.internal/collect", "http://[fd00:ec2::254]/x", "https://100.100.100.200/x"] {
        let (status, _, body) = turn_on(&dana, url);
        assert_eq!(status, 200, "{body}");
        let said: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(said["error"], "refused_address", "{url}: {said}");
        assert!(said["message"].as_str().unwrap().contains("metadata"), "{said}");
    }
    let mut client = f.client();
    assert!(client.query_opt("SELECT 1 FROM sepia.settings WHERE key = 'siem'", &[]).unwrap().is_none());
    assert!(client.query_opt("SELECT 1 FROM sepia.sealed_keys WHERE slot = $1", &[&audit::SINK_SLOT]).unwrap().is_none());
    assert!(!kept(&f).contains("hunter2"));
}

#[test]
fn the_sink_takes_the_log_in_batches_with_the_token_only_in_its_header() {
    let f = Fixture::new(FLEET);
    let mut e = f.engine();
    let dana = f.manager(&mut e);
    let siem = Siem::start();
    for auth in ["bearer", "hmac"] {
        let on = setups::change(&mut e, &dana, &json!({ "do": "turn_on", "setup": "siem", "fields": { "url": siem.url, "auth": auth, "token": TOKEN } }));
        assert_eq!(on["on"], "siem", "{on}");
    }
    // The check sent an empty batch each time, signed the way the choice says.
    let checks = siem.got();
    assert_eq!(checks.len(), 2);
    assert!(checks[0].0.contains(&format!("Authorization: Bearer {TOKEN}")), "{}", checks[0].0);
    assert!(checks[0].0.starts_with("POST /collect?stream=sepia HTTP/1.1"), "{}", checks[0].0);
    assert!(checks[1].0.contains("X-Sepia-Signature: sha256=") && !checks[1].0.contains(TOKEN), "{}", checks[1].0);
    // The read says it's on and where the token comes from, never the token.
    let read = setups::read(&mut e, &dana);
    assert_eq!(read["siem"]["on"], true, "{read}");
    assert_eq!(read["siem"]["given"]["token"], "sealed");
    assert!(!read.to_string().contains("hunter2"));
    // The outbox sends the log from the start, as HMAC now, and goes on from where it got to.
    let mut client = f.client();
    let first = audit::send_to_sink(&mut client).unwrap();
    assert!(first["sent"].as_u64().unwrap() > 0, "{first}");
    let batches = siem.got();
    let (head, body) = batches.last().unwrap();
    let batch: Value = serde_json::from_str(body).unwrap();
    let events = batch["events"].as_array().unwrap();
    assert_eq!(events.first().unwrap()["id"].as_i64(), f.client().query_one("SELECT min(id) FROM sepia.audit", &[]).unwrap().get::<_, Option<i64>>(0));
    assert!(events.iter().any(|ev| ev["tool"] == "setups.turn_on"));
    assert!(!body.contains("hunter2") && !head.contains("hunter2"), "the token is never sent, nor in a batch");
    // The signature is an HMAC of TIMESTAMP.BODY under the token, as the webhook connector signs.
    let header = |name: &str| head.lines().find_map(|l| l.strip_prefix(&format!("{name}: "))).unwrap().to_string();
    let key = ring::hmac::Key::new(ring::hmac::HMAC_SHA256, TOKEN.as_bytes());
    let signed = format!("{}.{body}", header("X-Sepia-Timestamp"));
    let tag: String = ring::hmac::sign(&key, signed.as_bytes()).as_ref().iter().map(|b| format!("{b:02x}")).collect();
    assert_eq!(header("X-Sepia-Signature"), format!("sha256={tag}"));
    let up_to = first["up_to"].as_i64().unwrap();
    assert_eq!(client.query_one("SELECT sent_id FROM sepia.audit_sink", &[]).unwrap().get::<_, i64>(0), up_to);
    assert!(audit::send_to_sink(&mut client).unwrap().is_null(), "nothing new, nothing sent");
    // A batch the SIEM doesn't take stays, and is tried again from the same place.
    f.some_entries(&mut e, &dana, 2);
    *siem.status.lock().unwrap() = 401;
    assert_eq!(audit::send_to_sink(&mut client).unwrap()["problem"], "not_taken");
    assert_eq!(client.query_one("SELECT sent_id FROM sepia.audit_sink", &[]).unwrap().get::<_, i64>(0), up_to);
    let read = setups::read(&mut e, &dana);
    assert!(read["siem"]["pairs"].to_string().contains("didn't take"), "{read}");
    // Nothing kept anywhere a person or a log could see holds the token, and turning it off deletes it.
    assert!(!kept(&f).contains("hunter2"));
    let off = setups::change(&mut e, &dana, &json!({ "do": "turn_off", "setup": "siem" }));
    assert_eq!(off["off"], "siem", "{off}");
    assert!(client.query_opt("SELECT 1 FROM sepia.sealed_keys WHERE slot = $1", &[&audit::SINK_SLOT]).unwrap().is_none());
    assert!(audit::send_to_sink(&mut client).unwrap().is_null());
    // Everything this did is on the log, and the chain still holds.
    assert!(f.verify().holds());
}

/// An entry whose transaction commits after a later one was sent still reaches the SIEM, once.
#[test]
fn the_sink_never_passes_over_an_entry_that_commits_late() {
    let f = Fixture::new(LEDGER);
    let mut e = f.engine();
    let dana = f.manager(&mut e);
    let siem = Siem::start();
    let on = setups::change(&mut e, &dana, &json!({ "do": "turn_on", "setup": "siem", "fields": { "url": siem.url, "auth": "bearer", "token": TOKEN } }));
    assert_eq!(on["on"], "siem", "{on}");
    let entry = |tool| audit::Entry { actor_id: "dana", level: 1, model_version: "v", tool, outcome: "ok", ..Default::default() };
    let mut slow = f.client();
    let mut slow_txn = slow.transaction().unwrap();
    let slow_id = audit::append(&mut slow_txn, &entry("test.slow")).unwrap();
    let mut client = f.client();
    let fast_id = audit::write(&mut client, &entry("test.fast")).unwrap();
    assert!(fast_id > slow_id);
    assert_eq!(audit::send_to_sink(&mut client).unwrap()["up_to"], fast_id);
    slow_txn.commit().unwrap();
    let sent = audit::send_to_sink(&mut client).unwrap();
    assert_eq!((sent["sent"].as_u64(), sent["up_to"].as_i64()), (Some(1), Some(slow_id)), "{sent}");
    assert!(audit::send_to_sink(&mut client).unwrap().is_null());
    assert!(f.verify().holds(), "{:?}", f.verify().breaks);
}

/// Every line on the log is chained, so nothing in Sepia writes one but `audit.rs`: a plain INSERT would leave an entry
/// `verify` names as written around Sepia.
#[test]
fn nothing_writes_the_log_but_the_chain() {
    fn sources(dir: &std::path::Path, found: &mut Vec<std::path::PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                sources(&path, found);
            } else if path.extension().is_some_and(|e| e == "rs" || e == "py") {
                found.push(path);
            }
        }
    }
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut found = Vec::new();
    for dir in ["crates/engine/src", "crates/worker/src", "crates/gateway/src", "crates/actions/src", "crates/query/src", "crates/search/src", "connectors"] {
        sources(&root.join(dir), &mut found);
    }
    let writes = |text: &str| text.split("INSERT INTO sepia.audit").skip(1).any(|after| after.trim_start().starts_with('('));
    let around: Vec<String> = found
        .iter()
        .filter(|p| !p.ends_with("audit.rs") || !p.to_string_lossy().contains("engine"))
        .filter(|p| writes(&std::fs::read_to_string(p).unwrap_or_default()))
        .map(|p| p.display().to_string())
        .collect();
    assert!(around.is_empty(), "these write the audit log around its chain: use sepia_engine::audit::append or write. {around:?}");
    assert!(writes("INSERT INTO sepia.audit (actor_id) VALUES ('x')") && !writes("INSERT INTO sepia.audit_chain (one) VALUES (true)"));
}
