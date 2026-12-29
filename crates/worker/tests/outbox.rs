//! A flag leads to an agent's proposal, a person's approval and a write to another system, and a write that's
//! rejected or whose outcome is unknown ends up with a person. This runs the real engine, worker and connectors
//! against a local server shaped like Stripe's API, which can be told to fail, following samples/crm.
//! Needs the store from `docker compose up` in `deploy/`.
//!
//! `real_stripe_takes_the_write` runs the same story against Stripe's test mode, given a test key:
//! `SEPIA_SOURCE_BILLING_DSN=sk_test_... cargo test -p sepia-worker --test outbox -- --ignored --nocapture`

use crate::store;
use postgres::{Client, NoTls};
use sepia_engine::{Actor, Engine, actors};
use sepia_ontology::{Compiled, compile_full, read_dir};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

/// The sample's bindings with only billing, for trying a real write without a sales system.
const BILLING_ONLY: &str = r#"
language: "0.1"
sources:
  billing: { connector: stripe, timezone: UTC }
bindings:
  - object_type: Customer
    from: billing.v1.customers
    source_key: id
    columns:
      name: name
      email: { sql: "lower(src.email)" }
  - object_type: Invoice
    from: billing.v1.invoices
    source_key: id
    columns:
      billing_id: id
      number: number
      status: status
      disputed: { sql: "json_extract_string(src.metadata, '$.disputed') = 'true'" }
      total: { sql: "src.total / 100.0", currency_from: currency }
      due_on: due_date
    links:
      customer: { column: customer }
"#;

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn python() -> String {
    std::env::var("SEPIA_PYTHON").unwrap_or_else(|_| "python".to_string())
}

/// One request to the local server, over a plain socket, for what only a test does: telling it to fail.
fn http(port: u64, method: &str, path: &str, body: &str) -> String {
    let mut stream = TcpStream::connect(("127.0.0.1", port as u16)).unwrap();
    write!(stream, "{method} {path} HTTP/1.0\r\nContent-Length: {}\r\n\r\n{body}", body.len()).unwrap();
    let mut reply = String::new();
    stream.read_to_string(&mut reply).unwrap();
    reply.split("\r\n\r\n").nth(1).unwrap_or_default().to_string()
}

struct World {
    apis: Option<Child>,
    port: u64,
    billing: String,
    crm: Option<String>,
    raw: PathBuf,
    model: PathBuf,
    store: String,
    name: String,
}

impl World {
    fn new(label: &str) -> Self {
        let python = python();
        let parts: Vec<&str> = python.split_whitespace().collect();
        let (program, prefix) = parts.split_first().unwrap();
        let mut apis = Command::new(program).args(prefix).arg(repo().join("tests/fakes/apis.py")).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().expect("python runs");
        let mut line = String::new();
        BufReader::new(apis.stdout.take().unwrap()).read_line(&mut line).unwrap();
        let ports: Value = serde_json::from_str(&line).unwrap_or_else(|_| panic!("the servers didn't start: {line}"));
        let port = ports["stripe"].as_u64().unwrap();
        let billing = format!("http://127.0.0.1:{port}?key=sk_test_fake");
        let crm = format!("http://127.0.0.1:{}?client_id=fake-client&client_secret=fake-secret", ports["salesforce"]);
        Self::in_store(label, Some(apis), port, billing, Some(crm), repo().join("samples/crm"))
    }

    fn in_store(label: &str, apis: Option<Child>, port: u64, billing: String, crm: Option<String>, model: PathBuf) -> Self {
        let (name, store) = store::empty(&format!("outbox_{label}"));
        Self {
            apis,
            port,
            billing,
            crm,
            raw: std::env::temp_dir().join(format!("{name}-raw")),
            model,
            store,
            name,
        }
    }

    /// A copy of the sample's model, changed by `change`, for what the sample itself doesn't do.
    fn with_changed_model(mut self, change: impl Fn(&mut String, &mut String)) -> Self {
        let dir = std::env::temp_dir().join(format!("{}-model", self.name));
        std::fs::create_dir_all(dir.join("connectors")).unwrap();
        let sample = repo().join("samples/crm");
        std::fs::copy(sample.join("bindings.yaml"), dir.join("bindings.yaml")).unwrap();
        let (mut ontology, mut profile) = (std::fs::read_to_string(sample.join("ontology.yaml")).unwrap(), std::fs::read_to_string(sample.join("connectors/billing.yaml")).unwrap());
        // Git may have given these Windows line endings, which a test's text wouldn't match.
        ontology = ontology.replace("\r\n", "\n");
        profile = profile.replace("\r\n", "\n");
        change(&mut ontology, &mut profile);
        std::fs::write(dir.join("ontology.yaml"), ontology).unwrap();
        std::fs::write(dir.join("connectors/billing.yaml"), profile).unwrap();
        std::fs::copy(sample.join("connectors/crm.yaml"), dir.join("connectors/crm.yaml")).unwrap();
        self.model = dir;
        self
    }

    /// The sample's model with only billing behind it, for a real write that needs no sales system.
    fn use_billing_only_model(&mut self) {
        let dir = std::env::temp_dir().join(format!("{}-model", self.name));
        std::fs::create_dir_all(dir.join("connectors")).unwrap();
        let sample = repo().join("samples/crm");
        std::fs::copy(sample.join("ontology.yaml"), dir.join("ontology.yaml")).unwrap();
        std::fs::copy(sample.join("connectors/billing.yaml"), dir.join("connectors/billing.yaml")).unwrap();
        std::fs::copy(sample.join("connectors/crm.yaml"), dir.join("connectors/crm.yaml")).unwrap();
        std::fs::write(dir.join("bindings.yaml"), BILLING_ONLY).unwrap();
        self.model = dir;
        self.crm = None;
    }

    fn env(&self, command: &mut Command) {
        command.env("SEPIA_SOURCE_BILLING_DSN", &self.billing).env("SEPIA_ALLOW_LOCAL_SERVICES", "1");
        if let Some(crm) = &self.crm {
            command.env("SEPIA_SOURCE_CRM_DSN", crm);
        }
    }

    fn seed(&self, step: &str, extra: &[(&str, &str)]) {
        let python = python();
        let parts: Vec<&str> = python.split_whitespace().collect();
        let (program, prefix) = parts.split_first().unwrap();
        let mut command = Command::new(program);
        command.args(prefix).arg(repo().join("samples/crm/seed.py")).arg(step);
        self.env(&mut command);
        for (name, value) in extra {
            command.env(name, value);
        }
        let output = command.output().unwrap();
        assert!(output.status.success(), "seed {step}: {} {}", String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
    }

    fn sync(&self) -> Value {
        let mut command = Command::new(env!("CARGO_BIN_EXE_sepia-worker"));
        self.env(&mut command);
        command.arg("sync").arg(&self.model).args(["--store", &self.store, "--python", &python()]).arg("--raw").arg(&self.raw).current_dir(repo());
        let output = command.output().unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        let verdict: Value = serde_json::from_str(stdout.lines().last().unwrap_or_default()).unwrap_or_else(|_| panic!("no verdict: {stdout} {}", String::from_utf8_lossy(&output.stderr)));
        assert_eq!(verdict["ok"], true, "{verdict}");
        verdict["sync"].clone()
    }

    /// One round of the outbox worker.
    fn outbox(&self) -> Value {
        let mut command = Command::new(env!("CARGO_BIN_EXE_sepia-worker"));
        self.env(&mut command);
        let verdict = self.worker_outbox(&mut command);
        assert_eq!(verdict["ok"], true, "{verdict}");
        verdict["outbox"].clone()
    }

    fn worker_outbox(&self, command: &mut Command) -> Value {
        command.current_dir(repo()).arg("outbox").arg(&self.model).args(["--once", "--store", &self.store, "--python", &python()]);
        let output = command.output().unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        serde_json::from_str(stdout.lines().last().unwrap_or_default()).unwrap_or_else(|_| panic!("no verdict: {stdout} {}", String::from_utf8_lossy(&output.stderr)))
    }

    fn client(&self) -> Client {
        Client::connect(&self.store, NoTls).unwrap()
    }

    fn one(&self, sql: &str) -> Option<String> {
        self.client().query_opt(sql, &[]).unwrap().and_then(|r| r.get(0))
    }

    fn count(&self, sql: &str) -> i64 {
        self.client().query_one(sql, &[]).unwrap().get(0)
    }

    /// The invoice of the customer with this email, as a record.
    fn invoice_of(&self, email: &str) -> String {
        let id = self.one(&format!(
            "SELECT i._id FROM objects.\"Invoice\" i
             JOIN sepia.links l ON l.from_type = 'Invoice' AND l.link = 'customer' AND l.from_id = i._id
             JOIN objects.\"Customer\" c ON c._id = l.to_id WHERE c.email = '{email}'"
        ));
        format!("Invoice/{}", id.unwrap_or_else(|| panic!("no invoice for {email}")))
    }

    fn fail_next(&self, mode: &str, times: i64) {
        http(self.port, "POST", "/_fail", &json!({ "mode": mode, "times": times }).to_string());
    }

    /// What the server really applied, whatever came back.
    fn applied(&self) -> Vec<Value> {
        serde_json::from_str::<Value>(&http(self.port, "GET", "/_applied", "")).unwrap().as_array().unwrap().clone()
    }

    fn try_again_now(&self) {
        self.client().batch_execute("UPDATE sepia.outbox SET next_attempt = now() WHERE finished_at IS NULL").unwrap();
    }

    fn compiled(&self) -> Compiled {
        compile_full(&read_dir(&self.model).unwrap()).unwrap_or_else(|o| panic!("{:#?}", o.errors))
    }
}

impl Drop for World {
    fn drop(&mut self) {
        if let Some(apis) = &mut self.apis {
            let _ = apis.kill();
            let _ = apis.wait();
        }
        let _ = std::fs::remove_dir_all(&self.raw);
        let _ = std::fs::remove_dir_all(std::env::temp_dir().join(format!("{}-model", self.name)));
        store::drop(&self.name);
    }
}

struct Cast {
    agent: Actor,
    dana: Actor,
}

fn cast(world: &World, compiled: &Compiled, e: &mut Engine<'_>) -> Cast {
    let sales = ["sales".to_string()];
    let mut client = world.client();
    let agent = actors::add(&mut client, &compiled.ontology, "collections", "agent", "internal", &sales, None).unwrap();
    let dana = actors::add(&mut client, &compiled.ontology, "dana", "person", "internal", &sales, None).unwrap();
    Cast { agent: e.authenticate(&agent).unwrap(), dana: e.authenticate(&dana).unwrap() }
}

/// The agent proposes writing an invoice off, and a person approves it, so it's ready for the outbox.
fn approved_write_off(e: &mut Engine<'_>, cast: &Cast, invoice: &str, key: &str) -> i64 {
    let proposed = e.call(&cast.agent, "run_action", &json!({ "object": invoice, "action": "write_off", "reason": "The customer says it won't pay.", "key": key }));
    assert_eq!(proposed["state"], "waiting", "{proposed}");
    let id = proposed["run"].as_i64().unwrap();
    let approved = e.call(&cast.dana, "decide", &json!({ "id": id, "decision": "approve" }));
    assert_eq!(approved["state"], "pending", "{approved}");
    id
}

fn disputed_world(label: &str) -> World {
    let world = World::new(label);
    world.seed("first", &[]);
    world.seed("dispute", &[]);
    world
}

#[test]
fn a_flag_leads_to_a_proposal_an_approval_and_a_write() {
    let world = disputed_world("story");
    world.sync();
    let compiled = world.compiled();
    let mut e = Engine::open(&compiled, &world.store).unwrap();
    let cast = cast(&world, &compiled, &mut e);
    let invoice = world.invoice_of("ana@acme.example");

    // The sync raised the flag, and the agent finds it.
    let flags = e.call(&cast.agent, "flags", &json!({ "severity": "high" }));
    let flag = flags["flags"].as_array().unwrap().iter().find(|f| f["object"] == invoice.as_str()).unwrap_or_else(|| panic!("no flag: {flags}"));
    assert_eq!(flag["rule"], "disputed_and_open");
    assert_eq!(flag["suggests"][0], "write_off");

    // It reads what it needs to decide, and proposes. Nothing has gone to billing.
    let prepared = e.call(&cast.agent, "prepare_action", &json!({ "object": invoice, "action": "write_off" }));
    assert_eq!(prepared["eyes"], 2);
    assert_eq!(prepared["allowed_now"], true);
    assert_eq!(prepared["calls"], "billing.mark_uncollectible");
    assert_eq!(prepared["context"]["customer.name"], "Acme Corp");
    // This agent isn't cleared for what the invoice is worth, and it's told so rather than given nothing.
    assert_eq!(prepared["context"]["total"], json!({ "withheld": true }));
    let proposed = e.call(&cast.agent, "run_action", &json!({ "object": invoice, "action": "write_off", "reason": "The customer says it won't pay.", "key": "first-try" }));
    assert_eq!(proposed["state"], "waiting", "{proposed}");
    let id = proposed["run"].as_i64().unwrap();
    assert!(world.applied().is_empty());
    assert_eq!(world.outbox()["sent"], json!([]));

    // It can't approve itself, and a person can.
    assert_eq!(e.call(&cast.agent, "decide", &json!({ "id": id, "decision": "approve" }))["error"], "people_only");
    let waiting = e.call(&cast.dana, "proposals", &json!({}));
    assert_eq!(waiting["runs"][0]["run"], id);
    assert_eq!(waiting["runs"][0]["reason"]["untrusted_text"], "The customer says it won't pay.");
    assert_eq!(waiting["runs"][0]["you_can_decide"], true);
    let approved = e.call(&cast.dana, "decide", &json!({ "id": id, "decision": "approve", "note": "Agreed." }));
    assert_eq!(approved["state"], "pending", "{approved}");
    assert!(world.applied().is_empty());

    // While it's on its way, the record says so, and nothing has changed yet.
    let opened = e.call(&cast.agent, "open", &json!({ "object": invoice }));
    assert_eq!(opened["proposals"][0]["state"], "pending");
    assert_eq!(opened["properties"]["written_off_at"], Value::Null);

    // The worker sends it, once.
    let round = world.outbox();
    assert_eq!(round["sent"][0]["state"], "done", "{round}");
    let applied = world.applied();
    assert_eq!(applied.len(), 1, "{applied:?}");
    assert_eq!(applied[0]["verb"], "mark_uncollectible");
    assert!(applied[0]["key"].as_str().unwrap().starts_with("sepia-"));
    assert_eq!(world.outbox()["sent"], json!([]));
    assert_eq!(world.applied().len(), 1);

    // The agent sees how it ended. The local change is made, and the history says so.
    let ended = e.call(&cast.agent, "proposal", &json!({ "id": id }));
    assert_eq!(ended["state"], "done", "{ended}");
    assert_eq!(ended["result"]["untrusted_text"]["status"], "uncollectible");
    let opened = e.call(&cast.agent, "open", &json!({ "object": invoice }));
    assert!(opened["properties"]["written_off_at"].is_string(), "{opened}");
    let history = e.call(&cast.agent, "history", &json!({ "object": invoice, "property": "written_off_at" }));
    assert_eq!(history["changes"][0]["source"], "action");

    // It can't be done twice, and the next sync brings the source's own status back, which closes the flag.
    let again = e.call(&cast.agent, "run_action", &json!({ "object": invoice, "action": "write_off", "reason": "Again.", "key": "second-try" }));
    assert_eq!(again["error"], "not_allowed");
    assert_eq!(world.count(&format!("SELECT count(*) FROM sepia.flags WHERE closed_at IS NULL AND rule = 'disputed_and_open' AND object_type || '/' || object_id = '{invoice}'")), 1);
    world.sync();
    assert_eq!(world.one(&format!("SELECT status FROM objects.\"Invoice\" WHERE 'Invoice/' || _id = '{invoice}'")).unwrap(), "uncollectible");
    // A sync didn't overwrite what Sepia owns.
    assert!(world.one(&format!("SELECT written_off_at::text FROM objects.\"Invoice\" WHERE 'Invoice/' || _id = '{invoice}'")).is_some());
    let flags = e.call(&cast.agent, "flags", &json!({ "severity": "high" }));
    assert!(!flags.to_string().contains(&invoice), "{flags}");
}

/// Live updates: a write the outbox sends tells a browser's open stream that the run and its record changed, through
/// `NOTIFY sepia_events` and the engine's listener, and what the worker sends on the channel is only a kind, a type and a level.
#[test]
fn a_sent_write_reaches_an_open_stream_with_only_its_kind_and_type() {
    let world = disputed_world("live");
    world.sync();
    let compiled = world.compiled();
    let mut e = Engine::open(&compiled, &world.store).unwrap();
    let cast = cast(&world, &compiled, &mut e);
    let invoice = world.invoice_of("ana@acme.example");
    approved_write_off(&mut e, &cast, &invoice, "live-try");

    // The engine serves over HTTP, as it does for a browser, and someone who reads invoices has the stream open.
    let watcher = actors::add(&mut world.client(), &compiled.ontology, "watcher", "person", "internal", &["sales".to_string()], None).unwrap();
    let live: &'static sepia_engine::live::Live = Box::leak(Box::new(sepia_engine::live::Live::new(None, world.compiled())));
    let server: &'static tiny_http::Server = Box::leak(Box::new(tiny_http::Server::http("127.0.0.1:0").unwrap()));
    let port = server.server_addr().to_ip().unwrap().port();
    let stop: &'static std::sync::atomic::AtomicBool = Box::leak(Box::new(std::sync::atomic::AtomicBool::new(false)));
    let store = world.store.clone();
    std::thread::spawn(move || sepia_http::http::serve_until(server, live, &store, 2, &sepia_http::http::App { dir: None, secure_cookie: false, worker: None, forwarded_for: false }, stop));
    let mut socket = TcpStream::connect(("127.0.0.1", port)).unwrap();
    write!(socket, "GET /api/events HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {watcher}\r\n\r\n").unwrap();
    let seen = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
    let into = seen.clone();
    std::thread::spawn(move || {
        let mut buffer = [0u8; 4096];
        while let Ok(n) = socket.read(&mut buffer) {
            if n == 0 {
                break;
            }
            into.lock().unwrap().push_str(&String::from_utf8_lossy(&buffer[..n]));
        }
    });
    let wait_for = |needle: &str| {
        let started = std::time::Instant::now();
        while started.elapsed() < std::time::Duration::from_secs(20) {
            if seen.lock().unwrap().contains(needle) {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        false
    };
    assert!(wait_for(": open"), "the stream didn't open: {}", seen.lock().unwrap());
    // What the worker puts on the channel, heard directly, and the engine's listener a moment to start.
    let mut listening = world.client();
    listening.batch_execute("LISTEN sepia_events").unwrap();
    std::thread::sleep(std::time::Duration::from_secs(2));

    let round = world.outbox();
    assert_eq!(round["sent"][0]["state"], "done", "{round}");
    assert!(wait_for(r#"{"kind":"runs","type":"Invoice"}"#), "the sent write didn't reach the stream: {}", seen.lock().unwrap());
    assert!(wait_for(r#"{"kind":"records","type":"Invoice"}"#), "{}", seen.lock().unwrap());
    stop.store(true, std::sync::atomic::Ordering::SeqCst);

    let mut heard = Vec::new();
    let mut notifications = listening.notifications();
    let mut waiting = notifications.timeout_iter(std::time::Duration::from_secs(1));
    while let Ok(Some(n)) = postgres::fallible_iterator::FallibleIterator::next(&mut waiting) {
        heard.push(n.payload().to_string());
    }
    assert!(!heard.is_empty(), "the worker sent nothing on the channel");
    for payload in &heard {
        let notice: Value = serde_json::from_str(payload).unwrap();
        // The record's level is for the engine alone, which tells only those cleared for it.
        assert!(notice.as_object().unwrap().keys().all(|k| ["kind", "type", "level"].contains(&k.as_str())), "the worker sent more than a kind, a type and a level: {payload}");
        assert!(notice["level"].is_i64(), "{payload}");
        assert_eq!(notice["type"], "Invoice", "{payload}");
    }
    let id = invoice.split_once('/').unwrap().1;
    assert!(!seen.lock().unwrap().contains(id), "the stream holds the invoice's id");
    assert!(!seen.lock().unwrap().contains("level"), "the stream holds the invoice's level: {}", seen.lock().unwrap());
}

#[test]
fn a_rejected_call_changes_nothing_and_raises_a_flag() {
    let world = disputed_world("rejected");
    world.sync();
    let compiled = world.compiled();
    let mut e = Engine::open(&compiled, &world.store).unwrap();
    let cast = cast(&world, &compiled, &mut e);
    let invoice = world.invoice_of("ben@bolt.example");
    let id = approved_write_off(&mut e, &cast, &invoice, "bolt");
    // Bolt pays before the worker gets to it, so billing refuses.
    let billing_id = invoice.trim_start_matches("Invoice/billing:");
    world.seed("pay", &[("SEPIA_SEED_INVOICE", billing_id)]);
    let round = world.outbox();
    assert_eq!(round["sent"][0]["state"], "rejected", "{round}");
    let ended = e.call(&cast.agent, "proposal", &json!({ "id": id }));
    assert_eq!(ended["state"], "rejected");
    assert!(ended["message"]["untrusted_text"].as_str().unwrap().contains("400"), "{ended}");
    assert_eq!(world.one(&format!("SELECT written_off_at::text FROM objects.\"Invoice\" WHERE 'Invoice/' || _id = '{invoice}'")), None);
    assert_eq!(world.applied().iter().filter(|a| a["verb"] == "mark_uncollectible").count(), 0);
    // A high flag says so, and marks what billing said as untrusted.
    let opened = e.call(&cast.agent, "open", &json!({ "object": invoice }));
    let flag = opened["flags"].as_array().unwrap().iter().find(|f| f["rule"] == "action_rejected").unwrap_or_else(|| panic!("no flag: {opened}"));
    assert_eq!(flag["severity"], "high");
    assert_eq!(flag["run"], id);
    assert!(flag["message"]["untrusted_text"].is_string());
    let number = flag["id"].as_i64().unwrap();
    assert_eq!(e.call(&cast.agent, "close_flag", &json!({ "id": number }))["error"], "people_only");
    assert_eq!(e.call(&cast.dana, "close_flag", &json!({ "id": number, "note": "Bolt paid." }))["closed"], true);
    // Nothing happened, so nothing's holding the action.
    let open_again = e.call(&cast.agent, "prepare_action", &json!({ "object": invoice, "action": "write_off" }));
    assert_eq!(open_again.get("in_progress"), None);
}

#[test]
fn a_dropped_connection_is_retried_with_the_same_key_and_only_happens_once() {
    let world = disputed_world("retry");
    world.sync();
    let compiled = world.compiled();
    let mut e = Engine::open(&compiled, &world.store).unwrap();
    let cast = cast(&world, &compiled, &mut e);
    let id = approved_write_off(&mut e, &cast, &world.invoice_of("ana@acme.example"), "acme");
    // It's applied, and the reply never arrives.
    world.fail_next("drop_after", 1);
    let round = world.outbox();
    assert_eq!(round["sent"][0]["state"], "pending", "{round}");
    assert_eq!(world.applied().len(), 1);
    assert_eq!(e.call(&cast.agent, "proposal", &json!({ "id": id }))["state"], "pending");
    // It waits before trying again, and nothing's sent during the wait.
    assert_eq!(world.count("SELECT count(*) FROM sepia.outbox o WHERE o.next_attempt > (SELECT max(a.at) FROM sepia.audit a WHERE a.actor_id = 'outbox' AND a.outcome = 'sending')"), 1);
    world.client().batch_execute("UPDATE sepia.outbox SET next_attempt = now() + interval '1 hour'").unwrap();
    assert_eq!(world.outbox()["sent"], json!([]));
    assert_eq!(world.count("SELECT attempts::bigint FROM sepia.outbox"), 1);
    world.try_again_now();
    // The same key gets the same reply, so billing doesn't do it twice.
    assert_eq!(world.outbox()["sent"][0]["state"], "done");
    assert_eq!(world.applied().len(), 1);
    assert_eq!(e.call(&cast.agent, "proposal", &json!({ "id": id }))["state"], "done");
    assert_eq!(world.count("SELECT attempts::bigint FROM sepia.outbox"), 2);
}

#[test]
fn a_limit_that_fails_on_a_retry_goes_to_a_person_because_the_first_try_may_have_worked() {
    let world = disputed_world("retrylimit");
    world.sync();
    let compiled = world.compiled();
    let mut e = Engine::open(&compiled, &world.store).unwrap();
    let cast = cast(&world, &compiled, &mut e);
    let invoice = world.invoice_of("ana@acme.example");
    let id = approved_write_off(&mut e, &cast, &invoice, "acme");
    world.fail_next("drop_after", 1);
    assert_eq!(world.outbox()["sent"][0]["state"], "pending");
    // Billing really did it, and a sync brings that back, so `status == 'open'` no longer holds.
    world.sync();
    world.try_again_now();
    let round = world.outbox();
    assert_eq!(round["sent"][0]["state"], "unknown", "{round}");
    let state = e.call(&cast.dana, "proposal", &json!({ "id": id }));
    assert!(state["message"]["untrusted_text"].as_str().unwrap().contains("may have gone through"), "{state}");
    // No flag says it was rejected, because it may not have been.
    assert_eq!(world.count("SELECT count(*) FROM sepia.flags WHERE kind = 'rejected'"), 0);
    assert_eq!(world.applied().len(), 1);
    assert_eq!(e.call(&cast.dana, "settle", &json!({ "id": id, "outcome": "done" }))["state"], "done");
}

#[test]
fn a_no_on_a_retry_goes_to_a_person_because_the_first_try_may_have_worked() {
    let world = disputed_world("retryno");
    world.sync();
    let compiled = world.compiled();
    let mut e = Engine::open(&compiled, &world.store).unwrap();
    let cast = cast(&world, &compiled, &mut e);
    let id = approved_write_off(&mut e, &cast, &world.invoice_of("ana@acme.example"), "acme");
    world.fail_next("drop_after", 1);
    assert_eq!(world.outbox()["sent"][0]["state"], "pending");
    world.try_again_now();
    // The connector can't even start this time, which says nothing about the first try.
    let mut command = Command::new(env!("CARGO_BIN_EXE_sepia-worker"));
    command.env_remove("SEPIA_SOURCE_BILLING_DSN");
    let verdict = world.worker_outbox(&mut command);
    assert_eq!(verdict["outbox"]["sent"][0]["state"], "unknown", "{verdict}");
    assert_eq!(world.count("SELECT count(*) FROM sepia.flags WHERE kind = 'rejected'"), 0);
    assert_eq!(e.call(&cast.dana, "proposal", &json!({ "id": id }))["state"], "unknown");
}

#[test]
fn limits_that_cant_be_worked_out_any_more_stop_it_instead_of_holding_it_forever() {
    let world = World::new("stuck").with_changed_model(|ontology, _| {
        *ontology = ontology.replace("allowed_if: \"status == 'open' && written_off_at == null\"", "allowed_if: \"status == 'open' && written_off_at == null && date(number) < today()\"");
    });
    world.seed("first", &[]);
    world.seed("dispute", &[]);
    world.sync();
    let compiled = world.compiled();
    let mut e = Engine::open(&compiled, &world.store).unwrap();
    let cast = cast(&world, &compiled, &mut e);
    let invoice = world.invoice_of("ana@acme.example");
    let set_number = |number: &str| world.client().batch_execute(&format!("UPDATE objects.\"Invoice\" SET number = '{number}' WHERE 'Invoice/' || _id = '{invoice}'")).unwrap();
    set_number("2020-01-01");
    let id = approved_write_off(&mut e, &cast, &invoice, "acme");
    set_number("not a date");
    let round = world.outbox();
    assert_eq!(round["sent"][0]["state"], "rejected", "{round}");
    assert!(world.applied().is_empty());
    let ended = e.call(&cast.dana, "proposal", &json!({ "id": id }));
    assert!(ended["message"]["untrusted_text"].as_str().unwrap().contains("can't be worked out"), "{ended}");
    // The audit log says so, the same as a call that went out.
    assert_eq!(world.count("SELECT count(*) FROM sepia.audit WHERE actor_id = 'outbox' AND outcome = 'rejected'"), 1);
}

#[test]
fn a_key_with_a_stray_line_ending_is_refused_without_being_repeated() {
    let world = disputed_world("crlf");
    world.sync();
    let compiled = world.compiled();
    let mut e = Engine::open(&compiled, &world.store).unwrap();
    let cast = cast(&world, &compiled, &mut e);
    let id = approved_write_off(&mut e, &cast, &world.invoice_of("ana@acme.example"), "acme");
    let mut command = Command::new(env!("CARGO_BIN_EXE_sepia-worker"));
    command.env("SEPIA_SOURCE_BILLING_DSN", "sk_test_a_real_secret\r");
    let verdict = world.worker_outbox(&mut command);
    assert_eq!(verdict["outbox"]["sent"][0]["state"], "rejected", "{verdict}");
    let ended = e.call(&cast.dana, "proposal", &json!({ "id": id }));
    assert!(!ended.to_string().contains("a_real_secret"), "{ended}");
    assert!(!verdict.to_string().contains("a_real_secret"), "{verdict}");
}

#[test]
fn what_leaves_the_firm_is_on_the_record_before_it_leaves() {
    let world = disputed_world("audit");
    world.sync();
    let compiled = world.compiled();
    let mut e = Engine::open(&compiled, &world.store).unwrap();
    let cast = cast(&world, &compiled, &mut e);
    let invoice = world.invoice_of("ana@acme.example");
    let id = approved_write_off(&mut e, &cast, &invoice, "acme");
    world.outbox();
    let rows = world.client().query("SELECT outcome, args, records FROM sepia.audit WHERE actor_id = 'outbox' ORDER BY id", &[]).unwrap();
    let outcomes: Vec<String> = rows.iter().map(|r| r.get(0)).collect();
    assert_eq!(outcomes, ["sending", "done"]);
    let args: Value = rows[0].get(1);
    assert_eq!(args["run"], id);
    assert_eq!(args["system"], "billing");
    assert_eq!(args["params"]["invoice_id"], invoice.trim_start_matches("Invoice/billing:"));
    assert_eq!(rows[0].get::<_, Vec<String>>(2), std::slice::from_ref(&invoice));
    // Who asked, and who agreed, are on the record too.
    assert_eq!(world.count(&format!("SELECT count(*) FROM sepia.audit WHERE actor_id = 'collections' AND tool = 'run_action' AND '{invoice}' = ANY(records)")), 1);
    assert_eq!(world.count(&format!("SELECT count(*) FROM sepia.audit WHERE actor_id = 'dana' AND tool = 'decide' AND '{invoice}' = ANY(records)")), 1);
}

#[test]
fn a_server_error_is_unsure_too() {
    let world = disputed_world("server");
    world.sync();
    let compiled = world.compiled();
    let mut e = Engine::open(&compiled, &world.store).unwrap();
    let cast = cast(&world, &compiled, &mut e);
    approved_write_off(&mut e, &cast, &world.invoice_of("ana@acme.example"), "acme");
    world.fail_next("server_error", 1);
    assert_eq!(world.outbox()["sent"][0]["state"], "pending");
    assert!(world.applied().is_empty());
    world.try_again_now();
    assert_eq!(world.outbox()["sent"][0]["state"], "done");
    assert_eq!(world.applied().len(), 1);
}

#[test]
fn after_giving_up_its_left_to_a_person_and_never_retried() {
    let world = disputed_world("unknown");
    world.sync();
    let compiled = world.compiled();
    let mut e = Engine::open(&compiled, &world.store).unwrap();
    let cast = cast(&world, &compiled, &mut e);
    let invoice = world.invoice_of("ana@acme.example");
    let id = approved_write_off(&mut e, &cast, &invoice, "acme");
    world.fail_next("drop_before", 99);
    for attempt in 1..=5 {
        let round = world.outbox();
        let want = if attempt == 5 { "unknown" } else { "pending" };
        assert_eq!(round["sent"][0]["state"], want, "attempt {attempt}: {round}");
        world.try_again_now();
    }
    assert_eq!(world.count("SELECT attempts::bigint FROM sepia.outbox"), 5);
    // It stays that way: nothing retries it, and it still holds the action, because it may have happened.
    assert_eq!(world.outbox()["sent"], json!([]));
    let state = e.call(&cast.agent, "proposal", &json!({ "id": id }));
    assert_eq!(state["state"], "unknown");
    assert!(state["message"]["untrusted_text"].is_string(), "{state}");
    assert_eq!(e.call(&cast.agent, "run_action", &json!({ "object": invoice, "action": "write_off", "reason": "Again.", "key": "again" }))["error"], "already_running");
    assert_eq!(world.one(&format!("SELECT written_off_at::text FROM objects.\"Invoice\" WHERE 'Invoice/' || _id = '{invoice}'")), None);
    // A person sees it, checks billing, and says it didn't happen, so it can be tried again.
    let listed = e.call(&cast.dana, "proposals", &json!({ "state": "unknown" }));
    assert_eq!(listed["runs"][0]["run"], id);
    assert_eq!(e.call(&cast.agent, "settle", &json!({ "id": id, "outcome": "not_done" }))["error"], "people_only");
    assert_eq!(e.call(&cast.dana, "settle", &json!({ "id": id, "outcome": "not_done", "note": "Billing shows nothing." }))["state"], "not_done");
    world.fail_next("drop_before", 0);
    let second = approved_write_off(&mut e, &cast, &invoice, "second");
    assert_eq!(world.outbox()["sent"][0]["state"], "done");
    assert_eq!(e.call(&cast.agent, "proposal", &json!({ "id": second }))["state"], "done");
    assert_eq!(world.applied().len(), 1);
}

#[test]
fn a_call_that_isnt_safe_to_repeat_is_unknown_at_once() {
    let world = World::new("unsafe").with_changed_model(|_, profile| *profile = profile.replace("idempotent: true", "idempotent: false"));
    world.seed("first", &[]);
    world.seed("dispute", &[]);
    world.sync();
    let compiled = world.compiled();
    let mut e = Engine::open(&compiled, &world.store).unwrap();
    let cast = cast(&world, &compiled, &mut e);
    let invoice = world.invoice_of("ana@acme.example");
    let id = approved_write_off(&mut e, &cast, &invoice, "acme");
    world.fail_next("drop_after", 1);
    let round = world.outbox();
    assert_eq!(round["sent"][0]["state"], "unknown", "{round}");
    assert_eq!(world.count("SELECT attempts::bigint FROM sepia.outbox"), 1);
    assert_eq!(world.applied().len(), 1);
    world.try_again_now();
    assert_eq!(world.outbox()["sent"], json!([]));
    assert_eq!(world.applied().len(), 1);
    // A person checks billing and finds it did happen, so the local changes apply.
    let settled = e.call(&cast.dana, "settle", &json!({ "id": id, "outcome": "done", "note": "It's uncollectible in billing." }));
    assert_eq!(settled["state"], "done", "{settled}");
    assert!(world.one(&format!("SELECT written_off_at::text FROM objects.\"Invoice\" WHERE 'Invoice/' || _id = '{invoice}'")).is_some());
}

#[test]
fn a_worker_that_stopped_part_way_doesnt_send_again_unless_its_safe() {
    let world = World::new("stopped").with_changed_model(|_, profile| *profile = profile.replace("idempotent: true", "idempotent: false"));
    world.seed("first", &[]);
    world.seed("dispute", &[]);
    world.sync();
    let compiled = world.compiled();
    let mut e = Engine::open(&compiled, &world.store).unwrap();
    let cast = cast(&world, &compiled, &mut e);
    approved_write_off(&mut e, &cast, &world.invoice_of("ana@acme.example"), "acme");
    // The attempt is on record with no result, which is what a worker leaves if it dies mid-call.
    world.client().batch_execute("UPDATE sepia.outbox SET attempts = 1").unwrap();
    let round = world.outbox();
    assert_eq!(round["sent"][0]["state"], "unknown", "{round}");
    assert!(world.applied().is_empty());
}

/// An install that started no outbox worker sent nothing it approved, and one that starts now doesn't send what nobody
/// expects any more: what waited more than 7 days ends, saying so, and what waited less is sent.
#[test]
fn what_was_approved_long_ago_and_never_tried_isnt_sent() {
    let world = disputed_world("long_ago");
    world.sync();
    let compiled = world.compiled();
    let mut e = Engine::open(&compiled, &world.store).unwrap();
    let cast = cast(&world, &compiled, &mut e);
    let invoice = world.invoice_of("ana@acme.example");
    let waited = |days: i64| world.client().batch_execute(&format!("UPDATE sepia.outbox SET next_attempt = now() - interval '{days} days' WHERE finished_at IS NULL")).unwrap();
    let old = approved_write_off(&mut e, &cast, &invoice, "old");
    waited(8);
    let round = world.outbox();
    assert_eq!(round["sent"][0]["state"], "rejected", "{round}");
    assert!(world.applied().is_empty(), "it was sent");
    let ended = e.call(&cast.agent, "proposal", &json!({ "id": old }));
    assert!(ended["message"]["untrusted_text"].as_str().unwrap().contains("Ask for it again if it's still needed."), "{ended}");
    assert_eq!(world.outbox()["sent"], json!([]), "it's over");
    // Asked for again, it's sent, and so it would be after some days.
    approved_write_off(&mut e, &cast, &invoice, "again");
    waited(6);
    let round = world.outbox();
    assert_eq!(round["sent"][0]["state"], "done", "{round}");
    assert_eq!(world.applied().len(), 1);
}

#[test]
fn its_limits_are_checked_again_just_before_its_sent() {
    let world = disputed_world("limits");
    world.sync();
    let compiled = world.compiled();
    let mut e = Engine::open(&compiled, &world.store).unwrap();
    let cast = cast(&world, &compiled, &mut e);
    let invoice = world.invoice_of("ana@acme.example");
    let id = approved_write_off(&mut e, &cast, &invoice, "acme");
    world.client().batch_execute(&format!("UPDATE objects.\"Invoice\" SET written_off_at = now() WHERE 'Invoice/' || _id = '{invoice}'")).unwrap();
    let round = world.outbox();
    assert_eq!(round["sent"][0]["state"], "rejected", "{round}");
    assert!(world.applied().is_empty());
    let ended = e.call(&cast.agent, "proposal", &json!({ "id": id }));
    assert!(ended["message"]["untrusted_text"].as_str().unwrap().contains("no longer allowed"), "{ended}");
}

#[test]
fn local_changes_that_cant_apply_after_a_call_go_to_a_person() {
    let world = World::new("local").with_changed_model(|ontology, _| {
        let rule = "    rules:\n      never_written_off: { kind: invariant, must: \"written_off_at == null\", meaning: \"We don't write anything off this year.\" }\n      disputed_and_open:";
        *ontology = ontology.replace("    rules:\n      disputed_and_open:", rule);
    });
    world.seed("first", &[]);
    world.seed("dispute", &[]);
    world.sync();
    let compiled = world.compiled();
    let mut e = Engine::open(&compiled, &world.store).unwrap();
    let cast = cast(&world, &compiled, &mut e);
    let invoice = world.invoice_of("ana@acme.example");
    let id = approved_write_off(&mut e, &cast, &invoice, "acme");
    let round = world.outbox();
    assert_eq!(round["sent"][0]["state"], "unknown", "{round}");
    // It did happen in billing, and nothing's lost: the person is told exactly that, with what came back.
    assert_eq!(world.applied().len(), 1);
    let state = e.call(&cast.dana, "proposal", &json!({ "id": id }));
    assert!(state["message"]["untrusted_text"].as_str().unwrap().contains("accepted"), "{state}");
    assert_eq!(state["result"]["untrusted_text"]["status"], "uncollectible");
    assert_eq!(world.one(&format!("SELECT written_off_at::text FROM objects.\"Invoice\" WHERE 'Invoice/' || _id = '{invoice}'")), None);
    // The rule still stops the local change, so the honest way out says it happened without it.
    assert_eq!(e.call(&cast.dana, "settle", &json!({ "id": id, "outcome": "done" }))["error"], "breaks_a_rule");
    let settled = e.call(&cast.dana, "settle", &json!({ "id": id, "outcome": "done_without_changes", "note": "It's uncollectible in billing." }));
    assert_eq!(settled["state"], "done", "{settled}");
    assert_eq!(world.one(&format!("SELECT written_off_at::text FROM objects.\"Invoice\" WHERE 'Invoice/' || _id = '{invoice}'")), None);
}

#[test]
fn a_login_stays_out_of_what_comes_back_and_a_bad_one_sends_nothing() {
    let world = disputed_world("login");
    world.sync();
    let compiled = world.compiled();
    let mut e = Engine::open(&compiled, &world.store).unwrap();
    let cast = cast(&world, &compiled, &mut e);
    let id = approved_write_off(&mut e, &cast, &world.invoice_of("ana@acme.example"), "acme");
    // A live key is refused before anything's sent, without being repeated.
    let mut command = Command::new(env!("CARGO_BIN_EXE_sepia-worker"));
    command.env("SEPIA_SOURCE_BILLING_DSN", "sk_live_a_real_secret");
    let verdict = world.worker_outbox(&mut command);
    assert_eq!(verdict["outbox"]["sent"][0]["state"], "rejected", "{verdict}");
    let ended = e.call(&cast.dana, "proposal", &json!({ "id": id }));
    let said = ended["message"]["untrusted_text"].as_str().unwrap();
    assert!(said.contains("test key") && !said.contains("sk_live_a_real_secret"), "{said}");
    assert!(world.applied().is_empty());
    // With no login at all, it says which variable to set, and sends nothing.
    let second = approved_write_off(&mut e, &cast, &world.invoice_of("ben@bolt.example"), "bolt");
    let mut command = Command::new(env!("CARGO_BIN_EXE_sepia-worker"));
    command.env_remove("SEPIA_SOURCE_BILLING_DSN");
    let verdict = world.worker_outbox(&mut command);
    assert_eq!(verdict["outbox"]["sent"][0]["state"], "rejected", "{verdict}");
    let ended = e.call(&cast.dana, "proposal", &json!({ "id": second }));
    assert!(ended["message"]["untrusted_text"].as_str().unwrap().contains("SEPIA_SOURCE_BILLING_DSN"), "{ended}");
}

/// The story with only billing, which is all a real write needs. It works the same against either server.
fn billing_only_story(world: &World, tag: &str) {
    world.seed("billing_only", &[("SEPIA_SEED_TAG", tag)]);
    let stats = world.sync();
    println!("first sync: {}", stats["flags"]);
    let compiled = world.compiled();
    let mut e = Engine::open(&compiled, &world.store).unwrap();
    let cast = cast(world, &compiled, &mut e);
    let (written_off, paid) = (world.invoice_of(&format!("{tag}-acme@seed.sepia.example")), world.invoice_of(&format!("{tag}-bolt@seed.sepia.example")));
    for invoice in [&written_off, &paid] {
        let flags = e.call(&cast.agent, "flags", &json!({ "type": "Invoice" }));
        assert!(flags.to_string().contains(invoice.as_str()), "no flag on {invoice}: {flags}");
    }
    // The write billing accepts.
    let first = approved_write_off(&mut e, &cast, &written_off, "write-off");
    let round = world.outbox();
    println!("write: {round}");
    assert_eq!(round["sent"][0]["state"], "done", "{round}");
    let ended = e.call(&cast.agent, "proposal", &json!({ "id": first }));
    println!("{ended}");
    assert_eq!(ended["result"]["untrusted_text"]["status"], "uncollectible");
    // The write billing refuses, because the invoice has since been paid there.
    let second = approved_write_off(&mut e, &cast, &paid, "paid");
    world.seed("pay", &[("SEPIA_SEED_INVOICE", paid.trim_start_matches("Invoice/billing:"))]);
    let round = world.outbox();
    println!("refused: {round}");
    assert_eq!(round["sent"][0]["state"], "rejected", "{round}");
    println!("{}", e.call(&cast.agent, "proposal", &json!({ "id": second })));
    // Billing says so itself on the next read, and the flags follow.
    world.sync();
    assert_eq!(world.one(&format!("SELECT status FROM objects.\"Invoice\" WHERE 'Invoice/' || _id = '{written_off}'")).unwrap(), "uncollectible");
    assert_eq!(world.one(&format!("SELECT status FROM objects.\"Invoice\" WHERE 'Invoice/' || _id = '{paid}'")).unwrap(), "paid");
    assert!(world.one(&format!("SELECT written_off_at::text FROM objects.\"Invoice\" WHERE 'Invoice/' || _id = '{written_off}'")).is_some());
    assert_eq!(world.one(&format!("SELECT written_off_at::text FROM objects.\"Invoice\" WHERE 'Invoice/' || _id = '{paid}'")), None);
    let flags = e.call(&cast.agent, "flags", &json!({ "type": "Invoice", "severity": "high" }));
    assert!(!flags.to_string().contains(&format!("\"object\":\"{written_off}\",\"rule\":\"disputed_and_open\"")), "{flags}");
}

#[test]
fn the_story_with_only_billing_works_against_the_local_server() {
    let mut world = World::new("billingonly");
    world.use_billing_only_model();
    billing_only_story(&world, "local");
}

#[test]
#[ignore = "needs a Stripe test key in SEPIA_SOURCE_BILLING_DSN"]
fn real_stripe_takes_the_write() {
    let key = std::env::var("SEPIA_SOURCE_BILLING_DSN").expect("set SEPIA_SOURCE_BILLING_DSN to a Stripe test key");
    assert!(key.starts_with("sk_test_"), "this only runs against Stripe's test mode");
    let mut world = World::in_store("real", None, 0, key, None, PathBuf::new());
    world.use_billing_only_model();
    billing_only_story(&world, &format!("run-{}", std::process::id()));
}

// A supplier's messaging system: the AdventureWorks sample's profile, on the fake supplier

/// Enough of a supply chain to order a part and hear back. Only the supplier's messages come from a source, so the
/// rest is written into the store by the test.
const SUPPLY_ONTOLOGY: &str = r#"
language: "0.1"
levels: [public, internal, confidential, restricted]
compartments: [procurement, finance]
object_types:
  Supplier:
    meaning: "A firm we buy parts from."
    title: name
    key_properties: [account_number]
    properties:
      name: { type: string, required: true, meaning: "Its name." }
      account_number: { type: string, required: true, meaning: "Its account in the supplier messaging system." }
    security:
      read: { level: internal, compartments: [procurement] }
  Part:
    meaning: "Something we buy."
    title: name
    key_properties: [product_number]
    properties:
      name: { type: string, required: true, meaning: "Its name." }
      product_number: { type: string, required: true, meaning: "Its number." }
    actions:
      draft_purchase_order:
        meaning: "Draft an order for this part."
        use_when: "We need more."
        context: [supply_options]
        params:
          supply_option: { type: SupplyOption, meaning: "Who to buy from." }
          quantity: { type: integer, meaning: "How many." }
        allowed_if: "params.quantity > 0 && params.supply_option.part == this"
        effects:
          - create: PurchaseOrder
            set:
              order_number: "'Draft ' + product_number"
              status: pending
              quantity: params.quantity
              value: "params.supply_option.standard_price * params.quantity"
            link: { supplier: params.supply_option.supplier, part: this }
        undo: irreversible
    security:
      read: { level: internal, compartments: [procurement] }
      actions:
        draft_purchase_order: { run: { level: internal }, eyes: 0 }
  SupplyOption:
    meaning: "What a supplier charges for a part."
    title: label
    properties:
      standard_price: { type: money, required: true, meaning: "Its price for one." }
    links:
      supplier: { to: Supplier, cardinality: one, inverse: supply_options, required: true, meaning: "Who sells it." }
      part: { to: Part, cardinality: one, inverse: supply_options, required: true, meaning: "What they sell." }
    functions:
      label: { returns: string, expression: "supplier.name + ' / ' + part.name", meaning: "Who and what." }
    security:
      read: { level: internal, compartments: [procurement] }
  PurchaseOrder:
    meaning: "An order we place."
    title: order_number
    key_properties: [status, quantity, supplier_reference]
    properties:
      order_number: { type: string, required: true, meaning: "Its number." }
      status: { type: enum, values: [pending, approved], required: true, meaning: "Where it stands." }
      quantity: { type: integer, meaning: "How many." }
      value: { type: money, meaning: "What it costs." }
      sent_at: { type: timestamp, meaning: "When it went to the supplier." }
      supplier_reference: { type: string, meaning: "The supplier's number for it." }
    links:
      supplier: { to: Supplier, cardinality: one, inverse: orders, required: true, meaning: "Who it's with." }
      part: { to: Part, cardinality: one, inverse: orders, meaning: "What it's for." }
    actions:
      send_purchase_order:
        meaning: "Send it to the supplier."
        use_when: "It's right."
        context: [quantity, value]
        allowed_if: "status == 'pending' && sent_at == null"
        effects:
          - call: supplier_comms.place_order
            with: { supplier_account: supplier.account_number, order_number: order_number, part_number: part.product_number, quantity: quantity, value: value }
        on_done:
          - set: { sent_at: now(), status: approved, supplier_reference: result.supplier_reference }
        undo: irreversible
    security:
      read: { level: internal, compartments: [procurement] }
      actions:
        send_purchase_order: { run: { level: internal }, eyes: 0 }
      releases:
        - { to: supplier_comms, fields: [supplier.account_number, order_number, part.product_number, quantity, value] }
  SupplierMessage:
    meaning: "Something a supplier told us."
    title: kind
    key_properties: [supplier_reference, order_number, promised_date, received_at]
    properties:
      supplier_reference: { type: string, meaning: "The supplier's number for the order." }
      order_number: { type: string, required: true, meaning: "Our number for the order." }
      part_number: { type: string, meaning: "The part." }
      kind: { type: string, required: true, meaning: "What sort of message." }
      text: { type: text, meaning: "What it said." }
      promised_date: { type: date, meaning: "The date it gave." }
      received_at: { type: timestamp, meaning: "When it came." }
    security:
      read: { level: internal, compartments: [procurement] }
"#;

const SUPPLY_BINDINGS: &str = r#"
language: "0.1"
sources:
  supplier_comms: { connector: rest }
bindings:
  - object_type: SupplierMessage
    from: supplier_comms.api.supplier_messages
    source_key: id
    columns:
      supplier_reference: supplier_reference
      order_number: order_number
      part_number: part_number
      kind: kind
      text: text
      promised_date: promised_date
      received_at: received_at
"#;

/// A store, a model, and the fake supplier, whose address and key the connector is given as the system's login.
struct Supply {
    fake: Child,
    port: u64,
    model: PathBuf,
    raw: PathBuf,
    store: String,
    name: String,
}

impl Supply {
    fn new(label: &str) -> Self {
        let python = python();
        let parts: Vec<&str> = python.split_whitespace().collect();
        let (program, prefix) = parts.split_first().unwrap();
        let mut fake = Command::new(program).args(prefix).arg(repo().join("tests/fakes/supplier.py")).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().expect("python runs");
        let mut line = String::new();
        BufReader::new(fake.stdout.take().unwrap()).read_line(&mut line).unwrap();
        let port = serde_json::from_str::<Value>(&line).unwrap_or_else(|_| panic!("the supplier didn't start: {line}"))["port"].as_u64().unwrap();
        let (name, store) = store::empty(&format!("outbox_supply_{label}"));
        let model = std::env::temp_dir().join(format!("{name}-model"));
        std::fs::create_dir_all(model.join("connectors")).unwrap();
        std::fs::write(model.join("ontology.yaml"), SUPPLY_ONTOLOGY).unwrap();
        std::fs::write(model.join("bindings.yaml"), SUPPLY_BINDINGS).unwrap();
        std::fs::copy(repo().join("samples/adventureworks/connectors/supplier_comms.yaml"), model.join("connectors/supplier_comms.yaml")).unwrap();
        Self { fake, port, model, raw: std::env::temp_dir().join(format!("{name}-raw")), store, name }
    }

    fn worker(&self, command: &str, extra: &[&str]) -> Value {
        let output = Command::new(env!("CARGO_BIN_EXE_sepia-worker"))
            .env("SEPIA_SOURCE_SUPPLIER_COMMS_DSN", format!("http://127.0.0.1:{}?key=supplier-test-key", self.port))
            .env("SEPIA_ALLOW_LOCAL_SERVICES", "1")
            .current_dir(repo())
            .arg(command)
            .arg(&self.model)
            .args(["--store", &self.store, "--python", &python()])
            .args(extra)
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        let verdict: Value = serde_json::from_str(stdout.lines().last().unwrap_or_default()).unwrap_or_else(|_| panic!("no verdict: {stdout} {}", String::from_utf8_lossy(&output.stderr)));
        assert_eq!(verdict["ok"], true, "{verdict}");
        verdict
    }

    fn sync(&self) -> Value {
        let raw = self.raw.to_string_lossy().to_string();
        self.worker("sync", &["--raw", &raw])["sync"].clone()
    }

    fn outbox(&self) -> Value {
        self.worker("outbox", &["--once"])["outbox"].clone()
    }

    fn post(&self, path: &str, body: Value) -> String {
        http(self.port, "POST", path, &body.to_string())
    }

    /// What the supplier really took, whatever came back.
    fn taken(&self) -> Vec<Value> {
        serde_json::from_str::<Value>(&http(self.port, "GET", "/_taken", "")).unwrap().as_array().unwrap().clone()
    }

    fn client(&self) -> Client {
        Client::connect(&self.store, NoTls).unwrap()
    }

    fn one(&self, sql: &str) -> Option<String> {
        self.client().query_opt(sql, &[]).unwrap().and_then(|r| r.get(0))
    }

    fn compiled(&self) -> Compiled {
        compile_full(&read_dir(&self.model).unwrap()).unwrap_or_else(|o| panic!("{:#?}", o.errors))
    }

    /// A supplier with this account, a part, and its terms, as the ERP would have them.
    fn stock(&self, account: &str) {
        self.client()
            .batch_execute(&format!(
                "INSERT INTO objects.\"Supplier\" (_id, _level, _first_sync, _last_change, name, account_number) VALUES ('S1', 1, 1, 1, 'Acme Bikes', '{account}');
                 INSERT INTO objects.\"Part\" (_id, _level, _first_sync, _last_change, name, product_number) VALUES ('P1', 1, 1, 1, 'Chain', 'CH');
                 INSERT INTO objects.\"SupplyOption\" (_id, _level, _first_sync, _last_change, standard_price__amount, standard_price__currency) VALUES ('O1', 1, 1, 1, 12, 'USD');
                 INSERT INTO sepia.links (from_type, link, from_id, to_type, to_id) VALUES ('SupplyOption', 'supplier', 'O1', 'Supplier', 'S1'), ('SupplyOption', 'part', 'O1', 'Part', 'P1');"
            ))
            .unwrap();
    }

    /// An agent drafts an order and sends it, which puts it in the outbox. It returns the order and the run.
    fn ordered(&self, e: &mut Engine<'_>, compiled: &Compiled) -> (String, i64) {
        let token = actors::add(&mut self.client(), &compiled.ontology, "buyer", "agent", "internal", &["procurement".to_string()], None).unwrap();
        let buyer = e.authenticate(&token).unwrap();
        let drafted = e.call(&buyer, "run_action", &json!({ "object": "Part/P1", "action": "draft_purchase_order", "params": { "supply_option": "SupplyOption/O1", "quantity": 20 }, "reason": "Stock is low.", "key": "draft" }));
        assert_eq!(drafted["state"], "done", "{drafted}");
        let order = format!("PurchaseOrder/{}", self.one("SELECT _id FROM objects.\"PurchaseOrder\"").unwrap());
        let sent = e.call(&buyer, "run_action", &json!({ "object": order, "action": "send_purchase_order", "reason": "It's right.", "key": "send" }));
        assert_eq!(sent["state"], "pending", "{sent}");
        (order, sent["run"].as_i64().unwrap())
    }
}

impl Drop for Supply {
    fn drop(&mut self) {
        let _ = self.fake.kill();
        let _ = self.fake.wait();
        let _ = std::fs::remove_dir_all(&self.raw);
        let _ = std::fs::remove_dir_all(&self.model);
        store::drop(&self.name);
    }
}

#[test]
fn an_order_goes_to_the_supplier_once_and_its_answer_comes_back_on_the_next_sync() {
    let supply = Supply::new("order");
    // The first sync makes the store, and the supplier has nothing to say yet.
    assert_eq!(supply.sync()["types"]["SupplierMessage"]["created"], 0);
    supply.stock("ACME");
    let compiled = supply.compiled();
    let mut e = Engine::open(&compiled, &supply.store).unwrap();
    let (order, run) = supply.ordered(&mut e, &compiled);
    assert!(supply.taken().is_empty(), "nothing leaves before the outbox sends it");

    // The connection drops after the supplier took it, so it's sent again with the same key, and taken once.
    supply.post("/_fail", json!({ "mode": "drop", "times": 1 }));
    assert_eq!(supply.outbox()["sent"][0]["state"], "pending", "it may have happened, and it's safe to repeat");
    supply.client().batch_execute("UPDATE sepia.outbox SET next_attempt = now() WHERE finished_at IS NULL").unwrap();
    let round = supply.outbox();
    assert_eq!(round["sent"][0]["state"], "done", "{round}");
    let taken = supply.taken();
    assert_eq!(taken.len(), 1, "{taken:?}");
    assert_eq!(taken[0]["path"], "/orders");
    assert_eq!(taken[0]["supplier_account"], "ACME");
    assert_eq!(taken[0]["order_number"], "Draft CH");
    assert_eq!(taken[0]["part_number"], "CH");
    assert_eq!(taken[0]["quantity"], 20);
    assert!(taken[0]["key"].as_str().unwrap().starts_with("sepia-"), "{taken:?}");

    // Its local changes are made from what came back.
    let id = order.trim_start_matches("PurchaseOrder/");
    let reference = supply.one(&format!("SELECT supplier_reference FROM objects.\"PurchaseOrder\" WHERE _id = '{id}'")).unwrap();
    assert_eq!(Some(reference.as_str()), taken[0]["supplier_reference"].as_str());
    assert_eq!(supply.one(&format!("SELECT status FROM objects.\"PurchaseOrder\" WHERE _id = '{id}'")).unwrap(), "approved");
    assert_eq!(supply.one(&format!("SELECT state FROM sepia.runs WHERE id = {run}")).unwrap(), "done");
    let attempts: i64 = supply.client().query_one("SELECT count(*) FROM sepia.audit WHERE tool = 'outbox' AND args->>'operation' = 'place_order'", &[]).unwrap().get(0);
    assert!(attempts >= 3, "every attempt is on the record before it leaves: {attempts}");

    // The supplier answers later, as a message the next sync reads.
    assert_eq!(supply.post("/_answer", json!({})), "{\"answered\": 1}");
    assert_eq!(supply.sync()["types"]["SupplierMessage"]["created"], 1);
    let message = supply.client().query_one("SELECT kind, order_number, promised_date IS NOT NULL, text FROM objects.\"SupplierMessage\" WHERE supplier_reference = $1", &[&reference]).unwrap();
    assert_eq!(message.get::<_, String>(0), "order_confirmed");
    assert_eq!(message.get::<_, String>(1), "Draft CH");
    assert!(message.get::<_, bool>(2));
    // Nothing more goes out, and asking the supplier again changes nothing.
    assert_eq!(supply.outbox()["sent"], json!([]));
    assert_eq!(supply.taken().len(), 1);
}

#[test]
fn an_order_the_supplier_refuses_changes_nothing_and_someone_hears() {
    let supply = Supply::new("refused");
    supply.sync();
    supply.stock("NOBODY");
    let compiled = supply.compiled();
    let mut e = Engine::open(&compiled, &supply.store).unwrap();
    let (order, run) = supply.ordered(&mut e, &compiled);
    assert_eq!(supply.outbox()["sent"][0]["state"], "rejected");
    let id = order.trim_start_matches("PurchaseOrder/");
    assert_eq!(supply.one(&format!("SELECT sent_at::text FROM objects.\"PurchaseOrder\" WHERE _id = '{id}'")), None);
    assert!(supply.one(&format!("SELECT message FROM sepia.runs WHERE id = {run}")).unwrap().contains("no account NOBODY"));
    let flagged: i64 = supply.client().query_one("SELECT count(*) FROM sepia.flags WHERE run_id = $1 AND closed_at IS NULL", &[&run]).unwrap().get(0);
    assert_eq!(flagged, 1);
    assert!(supply.taken().is_empty());
}
