//! Live updates: `GET /api/events` streams notices with no data to whoever is signed in, and a
//! notice about a type goes only to someone who may read it. Against real Postgres, over HTTP as the browser uses it.
//! Needs `docker compose up` in `deploy/`.
//!
//! Tickets are internal, and payroll is confidential and in finance, so `lena` reads tickets only and `fred` both.

use crate::store;
use postgres::{Client, NoTls};
use sepia_engine::live::Live;
use sepia_engine::{actors};
use sepia_http::http;
use sepia_ontology::{Compiled, Inputs, compile_full};
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const MODEL: &str = r#"
language: "0.1"
levels: [public, internal, confidential, restricted]
compartments: [finance]
object_types:
  Ticket:
    meaning: "A request someone raised."
    title: number
    properties:
      number: { type: string, required: true, meaning: "Its number." }
      note: { type: string, meaning: "A note, owned by Sepia." }
    actions:
      note_it:
        meaning: "Note something about this ticket."
        use_when: "Someone has looked at it."
        context: [number]
        params:
          note: { type: string, meaning: "The note." }
        effects:
          - set: { note: params.note }
        undo: irreversible
    security:
      read: { level: internal }
      actions:
        note_it: { run: { level: internal }, eyes: 0 }
  Payroll:
    meaning: "What one person is paid in a month."
    title: number
    properties:
      number: { type: string, required: true, meaning: "Its number." }
      note: { type: string, meaning: "A note, owned by Sepia." }
    actions:
      note_it:
        meaning: "Note something about this payroll."
        use_when: "Someone has checked it."
        context: [number]
        params:
          note: { type: string, meaning: "The note." }
        effects:
          - set: { note: params.note }
        undo: irreversible
    security:
      read: { level: confidential, compartments: [finance] }
      actions:
        note_it: { run: { level: confidential, compartments: [finance] }, eyes: 0 }
"#;

const DATA: &str = r#"
INSERT INTO sepia.model_versions (version, language, model) VALUES ('{version}', '0.1', '{}');
INSERT INTO sepia.syncs (version) VALUES ('{version}');
INSERT INTO objects."Ticket" (_id, _level, _first_sync, _last_change, number) VALUES ('T1', 1, 1, 1, 'TK-1');
INSERT INTO objects."Ticket" (_id, _level, _first_sync, _last_change, number) VALUES ('T2', 2, 1, 1, 'TK-2');
INSERT INTO objects."Payroll" (_id, _level, _first_sync, _last_change, number) VALUES ('P1', 2, 1, 1, 'PAY-7781');
"#;

const PASSWORD: &str = "a-long-enough-password";
const FROM_SEPIA: &str = "Content-Type: application/json\r\nX-Sepia: 1\r\n";
/// What a note written on payroll says, which must never be in anyone's stream.
const SECRET: &str = "salary-raised-to-9100";

struct Served {
    compiled: &'static Compiled,
    name: String,
    dsn: String,
    port: u16,
    stop: &'static AtomicBool,
    stopped: Arc<AtomicBool>,
}

impl Served {
    fn start() -> Self {
        let inputs = Inputs { ontology: MODEL.to_string(), bindings: None, connectors: Vec::new() };
        let compiled = compile_full(&inputs).unwrap_or_else(|outcome| panic!("the test model doesn't compile: {:#?}", outcome.errors));
        let (name, dsn) = store::seeded("events", &compiled.ontology, &DATA.replace("{version}", &compiled.version));
        let live: &'static Live = Box::leak(Box::new(Live::new(None, compile_full(&inputs).unwrap())));
        let compiled: &'static Compiled = Box::leak(Box::new(compiled));
        let server: &'static tiny_http::Server = Box::leak(Box::new(tiny_http::Server::http("127.0.0.1:0").unwrap()));
        let port = server.server_addr().to_ip().unwrap().port();
        let stop: &'static AtomicBool = Box::leak(Box::new(AtomicBool::new(false)));
        let stopped = Arc::new(AtomicBool::new(false));
        let (served, done) = (dsn.clone(), stopped.clone());
        std::thread::spawn(move || {
            http::serve_until(server, live, &served, 2, &http::App { dir: None, secure_cookie: false, worker: None, forwarded_for: false }, stop);
            done.store(true, Ordering::SeqCst);
        });
        Self { compiled, name, dsn, port, stop, stopped }
    }

    fn client(&self) -> Client {
        Client::connect(&self.dsn, NoTls).unwrap()
    }

    /// Adds a person with a password and signs them in, giving their cookie.
    fn person(&self, name: &str, level: &str, compartments: &[&str]) -> String {
        let compartments: Vec<String> = compartments.iter().map(|c| c.to_string()).collect();
        actors::add(&mut self.client(), &self.compiled.ontology, name, "person", level, &compartments, None).unwrap();
        actors::set_password(&mut self.client(), name, PASSWORD).unwrap();
        let (status, head, body) = request(self.port, "POST", "/api/sign-in", FROM_SEPIA, &json!({ "name": name, "password": PASSWORD }).to_string());
        assert_eq!(status, 200, "{body}");
        let line = head.lines().find(|l| l.to_lowercase().starts_with("set-cookie: sepia_login=")).unwrap_or_else(|| panic!("no login cookie in {head}"));
        format!("Cookie: {}\r\n", line["set-cookie: ".len()..].split(';').next().unwrap())
    }

    fn call(&self, who: &str, tool: &str, args: Value) -> Value {
        let (status, _, body) = request(self.port, "POST", &format!("/tools/{tool}"), &format!("{FROM_SEPIA}{who}"), &args.to_string());
        let answer: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
        assert_eq!(status, 200, "{tool}: {answer}");
        answer
    }

    fn audit(&self, tool: &str) -> Vec<(String, String)> {
        self.client().query("SELECT actor_id, outcome FROM sepia.audit WHERE tool = $1 ORDER BY id", &[&tool]).unwrap().iter().map(|r| (r.get(0), r.get(1))).collect()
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

/// A stream of live updates as a browser holds it: everything that's come so far, as it came.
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
        Self { seen, ended }
    }

    fn text(&self) -> String {
        self.seen.lock().unwrap().clone()
    }

    fn status(&self) -> u16 {
        self.wait_for("\r\n", Duration::from_secs(30));
        self.text().split_whitespace().nth(1).and_then(|s| s.parse().ok()).unwrap_or(0)
    }

    /// Waits until `needle` has come, and says whether it did.
    fn wait_for(&self, needle: &str, most: Duration) -> bool {
        let started = Instant::now();
        while started.elapsed() < most {
            if self.text().contains(needle) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        false
    }

    /// The notices that have come, each as the JSON it was sent as.
    fn notices(&self) -> Vec<Value> {
        self.text().lines().filter_map(|l| l.strip_prefix("data: ")).map(|d| serde_json::from_str(d).unwrap_or_else(|_| panic!("a notice isn't JSON: {d}"))).collect()
    }

    fn wait_until_ended(&self, most: Duration) -> bool {
        let started = Instant::now();
        while started.elapsed() < most {
            if self.ended.load(Ordering::SeqCst) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        false
    }
}

/// Every notice is a kind and at most a type: no id, value or count.
fn only_kind_and_type(notices: &[Value]) {
    for notice in notices {
        let keys: Vec<&String> = notice.as_object().unwrap().keys().collect();
        assert!(keys.iter().all(|k| *k == "kind" || *k == "type"), "a notice holds more than its kind and type: {notice}");
        assert!(["records", "decisions", "notes", "runs", "apps", "work"].contains(&notice["kind"].as_str().unwrap()), "{notice}");
    }
}

#[test]
fn guard_a_notice_about_a_type_someone_cant_read_never_reaches_them_and_none_holds_a_value() {
    let w = Served::start();
    let lena = w.person("lena", "internal", &[]);
    let fred = w.person("fred", "confidential", &["finance"]);
    let (low, high) = (Stream::open(w.port, &lena), Stream::open(w.port, &fred));
    assert_eq!((low.status(), high.status()), (200, 200), "{} {}", low.text(), high.text());
    assert!(low.wait_for(": open", Duration::from_secs(10)) && high.wait_for(": open", Duration::from_secs(10)));

    // Fred changes payroll and writes in its notes, then changes a ticket.
    let ran = w.call(&fred, "run_action", json!({ "object": "Payroll/P1", "action": "note_it", "reason": "Checked it.", "key": "payroll-note", "params": { "note": SECRET } }));
    assert!(ran.get("error").is_none(), "{ran}");
    let noted = w.call(&fred, "comment", json!({ "object": "Payroll/P1", "text": SECRET }));
    assert!(noted.get("error").is_none(), "{noted}");
    let ran = w.call(&fred, "run_action", json!({ "object": "Ticket/T1", "action": "note_it", "reason": "Checked it.", "key": "ticket-note", "params": { "note": "looked at" } }));
    assert!(ran.get("error").is_none(), "{ran}");

    // The ticket's notice reaches both, so anything sent before it has come too.
    assert!(low.wait_for(r#""type":"Ticket""#, Duration::from_secs(10)), "lena got no notice about the ticket: {}", low.text());
    assert!(high.wait_for(r#""type":"Ticket""#, Duration::from_secs(10)), "fred got no notice about the ticket: {}", high.text());
    let (to_low, to_high) = (low.notices(), high.notices());
    only_kind_and_type(&to_low);
    only_kind_and_type(&to_high);

    // Fred, who may read payroll, was told its records, runs and notes changed.
    for kind in ["records", "runs", "notes"] {
        assert!(to_high.contains(&json!({ "kind": kind, "type": "Payroll" })), "no {kind} notice about payroll for fred: {to_high:?}");
    }
    // Lena was told nothing about payroll, not even with its type taken out: she only knows the ticket changed.
    let raw = low.text();
    assert!(!raw.contains("Payroll"), "lena was told about payroll: {raw}");
    assert!(!to_low.iter().any(|n| n["kind"] == "notes"), "lena was told of a note she can't read: {to_low:?}");
    assert!(to_low.contains(&json!({ "kind": "records", "type": "Ticket" })), "{to_low:?}");

    // No stream ever holds a record's id, its number, or what was written.
    for text in [&raw, &high.text()] {
        for never in ["P1", "T1", "PAY-7781", "TK-1", SECRET, "looked at"] {
            assert!(!text.contains(never), "a stream holds {never}: {text}");
        }
    }

    // Opening a stream is on the audit log, as whoever opened it.
    let opened = w.audit("events");
    assert!(opened.contains(&("lena".to_string(), "ok".to_string())) && opened.contains(&("fred".to_string(), "ok".to_string())), "{opened:?}");
}

#[test]
fn guard_a_change_to_a_raised_record_is_told_only_to_who_may_read_that_record() {
    let w = Served::start();
    let lena = w.person("lena", "internal", &[]);
    let fred = w.person("fred", "confidential", &["finance"]);
    let (low, high) = (Stream::open(w.port, &lena), Stream::open(w.port, &fred));
    assert_eq!((low.status(), high.status()), (200, 200));
    assert!(low.wait_for(": open", Duration::from_secs(10)) && high.wait_for(": open", Duration::from_secs(10)));
    std::thread::sleep(Duration::from_secs(2));

    // Lena reads tickets, and T2 is one raised above her. Fred changes it and writes in its notes, and the worker
    // sends one about it at its level.
    let ran = w.call(&fred, "run_action", json!({ "object": "Ticket/T2", "action": "note_it", "reason": "Checked it.", "key": "raised-note", "params": { "note": SECRET } }));
    assert!(ran.get("error").is_none(), "{ran}");
    let noted = w.call(&fred, "comment", json!({ "object": "Ticket/T2", "text": SECRET }));
    assert!(noted.get("error").is_none(), "{noted}");
    let mut worker = w.client();
    sepia_schema::events::notify_at(&mut worker, "decisions", Some("Ticket"), Some(2)).unwrap();
    // One everyone gets comes last, so anything sent before it has come too.
    sepia_schema::events::notify(&mut worker, "apps", None).unwrap();
    assert!(low.wait_for(r#"{"kind":"apps"}"#, Duration::from_secs(10)) && high.wait_for(r#"{"kind":"apps"}"#, Duration::from_secs(10)));

    let (to_low, to_high) = (low.notices(), high.notices());
    only_kind_and_type(&to_low);
    only_kind_and_type(&to_high);
    for kind in ["records", "runs", "notes", "decisions"] {
        assert!(to_high.contains(&json!({ "kind": kind, "type": "Ticket" })), "no {kind} notice for fred: {to_high:?}");
    }
    assert!(!low.text().contains("Ticket"), "lena was told a ticket above them changed: {}", low.text());
}

#[test]
fn guard_a_notice_from_the_worker_comes_only_once_it_commits_and_only_to_who_may_read_it() {
    let w = Served::start();
    let lena = w.person("lena", "internal", &[]);
    let fred = w.person("fred", "confidential", &["finance"]);
    let (low, high) = (Stream::open(w.port, &lena), Stream::open(w.port, &fred));
    assert_eq!((low.status(), high.status()), (200, 200));
    assert!(low.wait_for(": open", Duration::from_secs(10)) && high.wait_for(": open", Duration::from_secs(10)));
    // The listener takes a moment to start listening once the server is up.
    std::thread::sleep(Duration::from_secs(2));

    // A change the worker makes sends its notice in the change's transaction, as the outbox and a sync do.
    let mut worker = w.client();
    let mut change = worker.transaction().unwrap();
    sepia_schema::events::notify(&mut change, "runs", Some("Payroll")).unwrap();
    std::thread::sleep(Duration::from_millis(1500));
    assert!(!high.text().contains("Payroll"), "a notice came before its change committed: {}", high.text());
    change.commit().unwrap();
    assert!(high.wait_for(r#"{"kind":"runs","type":"Payroll"}"#, Duration::from_secs(10)), "the worker's notice didn't come: {}", high.text());

    // One that rolls back is never sent.
    let mut change = worker.transaction().unwrap();
    sepia_schema::events::notify(&mut change, "records", Some("Payroll")).unwrap();
    change.rollback().unwrap();

    // Anything on the channel that isn't exactly a notice, such as one holding an id, is dropped.
    worker.execute("SELECT pg_notify('sepia_events', $1)", &[&r#"{"kind":"records","type":"Ticket","id":"T1"}"#]).unwrap();
    worker.execute("SELECT pg_notify('sepia_events', $1)", &[&r#"{"kind":"records","type":"Ticket/T1"}"#]).unwrap();
    // A notice with no type goes to everyone, and one about tickets to both.
    sepia_schema::events::notify(&mut worker, "apps", None).unwrap();
    sepia_schema::events::notify(&mut worker, "records", Some("Ticket")).unwrap();
    assert!(low.wait_for(r#"{"kind":"records","type":"Ticket"}"#, Duration::from_secs(10)), "{}", low.text());
    assert!(high.wait_for(r#"{"kind":"records","type":"Ticket"}"#, Duration::from_secs(10)), "{}", high.text());
    assert!(low.text().contains(r#"{"kind":"apps"}"#), "{}", low.text());

    let (to_low, to_high) = (low.notices(), high.notices());
    only_kind_and_type(&to_low);
    only_kind_and_type(&to_high);
    assert!(!low.text().contains("Payroll"), "lena was told about payroll: {}", low.text());
    assert!(!to_high.contains(&json!({ "kind": "records", "type": "Payroll" })), "a rolled-back change was told: {to_high:?}");
    for text in [low.text(), high.text()] {
        assert!(!text.contains("T1"), "a notice holding an id got through: {text}");
    }
}

#[test]
fn a_person_has_a_few_streams_at_most_and_nobody_signed_out_has_any() {
    let w = Served::start();
    let lena = w.person("lena", "internal", &[]);
    let open: Vec<Stream> = (0..sepia_engine::events::MOST_PER_PERSON).map(|_| Stream::open(w.port, &lena)).collect();
    for stream in &open {
        assert_eq!(stream.status(), 200, "{}", stream.text());
        assert!(stream.wait_for(": open", Duration::from_secs(10)));
    }
    // One more takes the place of her oldest, which is told so and ends, so she never has more than the most.
    let one_more = Stream::open(w.port, &lena);
    assert_eq!(one_more.status(), 200, "{}", one_more.text());
    // Which was oldest is the order the server took them in, so exactly one of the five is told.
    let started = Instant::now();
    while !open.iter().any(|s| s.text().contains("event: replaced")) && started.elapsed() < Duration::from_secs(10) {
        std::thread::sleep(Duration::from_millis(25));
    }
    let replaced: Vec<&Stream> = open.iter().filter(|s| s.text().contains("event: replaced")).collect();
    assert_eq!(replaced.len(), 1, "{:?}", open.iter().map(Stream::text).collect::<Vec<_>>());
    assert!(replaced[0].wait_until_ended(Duration::from_secs(10)) || replaced[0].text().contains("0\r\n\r\n"));
    assert_eq!(w.audit("events").iter().filter(|(who, outcome)| who == "lena" && outcome == "ok").count(), sepia_engine::events::MOST_PER_PERSON + 1);

    // Without a sign-in, or with one that's ended, there's no stream.
    assert_eq!(Stream::open(w.port, "").status(), 401);
    let (status, _, _) = request(w.port, "POST", "/api/sign-out", &format!("{FROM_SEPIA}{lena}"), "{}");
    assert_eq!(status, 200);
    assert_eq!(Stream::open(w.port, &lena).status(), 401);
}

#[test]
fn a_stop_ends_every_stream_and_isnt_held_open_by_them() {
    let w = Served::start();
    let lena = w.person("lena", "internal", &[]);
    let stream = Stream::open(w.port, &lena);
    assert_eq!(stream.status(), 200);
    assert!(stream.wait_for(": open", Duration::from_secs(10)));
    let asked = Instant::now();
    w.stop.store(true, Ordering::SeqCst);
    // The server's threads look every second, so it stops within a few, and the stream ends cleanly: the end of a
    // chunked answer, not a dropped connection.
    while !w.stopped.load(Ordering::SeqCst) {
        assert!(asked.elapsed() < Duration::from_secs(15), "the server didn't stop while a stream was open");
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(stream.wait_for("0\r\n\r\n", Duration::from_secs(5)), "the stream wasn't ended: {:?}", stream.text());
}
