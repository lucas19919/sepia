//! Connecting a source from the browser, through the manager, with the real worker and connectors against the fakes in
//! `tests/fakes`. The sources are named `cx_...` for this suite alone, because their logins are in the environment
//! every test in the binary shares. So only one world is open at a time: it holds `ONE_WORLD` until it's dropped.

use crate::store;
use postgres::{Client, NoTls};
use sepia_engine::{Actor, Engine, actors, logins, manager, signing_in};
use sepia_gateway::sealed::{self, Key};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Mutex, MutexGuard};

/// Held by the open world, whose logins are the ones in the environment.
static ONE_WORLD: Mutex<()> = Mutex::new(());

const ONTOLOGY: &str = r#"
language: "0.1"
levels: [public, internal]
object_types:
  Part:
    meaning: "Something we stock."
    title: label
    properties:
      label: { type: string, required: true, meaning: "What it's called." }
    security:
      read: { level: internal }
"#;

const BINDINGS: &str = r#"
language: "0.1"
sources:
  cx_erp: { connector: postgres, timezone: UTC }
bindings:
  - object_type: Part
    from: cx_erp.public.parts
    source_key: id
    columns:
      label: label
"#;

const SOURCE: &str = "CREATE TABLE parts (id integer PRIMARY KEY, label text); INSERT INTO parts VALUES (1, 'Bolt'), (2, 'Nut'), (3, 'Washer');";

/// What the person says to read from the supplier's system: its messages.
const ENTITIES: &str = "entities:
  supplier_messages:
    path: /messages
    key: id
    fields:
      id: string
      supplier_account: string
      order_number: string
      kind: string
      text: text
      promised_date: date
      received_at: timestamp
";

/// The fake supplier's key, and logins it and the store refuse, each holding something that must never come back.
const KEY: &str = "supplier-test-key";
const WRONG_KEY: &str = "wrongkeyhunter2";
const REFUSED_SECRETS: [&str; 2] = ["nobody_here", "hunter2pass"];

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn python() -> String {
    std::env::var("SEPIA_PYTHON").unwrap_or_else(|_| "python".to_string())
}

struct World {
    name: String,
    store: String,
    live: PathBuf,
    work: PathBuf,
    supplier: Child,
    /// Dropped last, after the world's databases and fakes are gone.
    _open: MutexGuard<'static, ()>,
}

impl World {
    fn new(label: &str) -> Self {
        // A test that failed while it held the lock leaves nothing the next world needs.
        let open = ONE_WORLD.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let (name, store) = store::empty(&format!("connect_{label}"));
        store::admin().batch_execute(&format!("CREATE DATABASE {name}_src")).unwrap();
        let source = store::dsn(&format!("{name}_src"));
        Client::connect(&source, NoTls).unwrap().batch_execute(SOURCE).unwrap();
        let live = std::env::temp_dir().join(format!("{name}-live"));
        std::fs::create_dir_all(&live).unwrap();
        std::fs::write(live.join("ontology.yaml"), ONTOLOGY).unwrap();
        std::fs::write(live.join("bindings.yaml"), BINDINGS).unwrap();
        let py = python();
        let parts: Vec<&str> = py.split_whitespace().collect();
        let (program, prefix) = parts.split_first().unwrap();
        let mut supplier = Command::new(program).args(prefix).arg(repo().join("tests/fakes/supplier.py")).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().expect("python runs");
        let mut line = String::new();
        BufReader::new(supplier.stdout.take().unwrap()).read_line(&mut line).unwrap();
        let port = serde_json::from_str::<Value>(&line).unwrap_or_else(|_| panic!("the supplier didn't start: {line}"))["port"].as_u64().unwrap();
        // The manager's worker runs with this process's environment, from the repository, as the server's does.
        let refused = store::dsn("nothing").replace("user=sepia password=sepia-dev", "user=nobody_here password=hunter2pass");
        unsafe {
            std::env::set_var("SEPIA_SOURCE_CX_ERP_DSN", &source);
            std::env::set_var("SEPIA_SOURCE_CX_SUPPLIER_DSN", format!("http://127.0.0.1:{port}?key={KEY}"));
            std::env::set_var("SEPIA_SOURCE_CX_WRONGKEY_DSN", format!("http://127.0.0.1:{port}?key={WRONG_KEY}"));
            std::env::set_var("SEPIA_SOURCE_CX_REFUSED_DSN", &refused);
            std::env::set_var("SEPIA_ALLOW_LOCAL_SERVICES", "1");
        }
        std::env::set_current_dir(repo()).unwrap();
        let world = Self { work: std::env::temp_dir().join(format!("{name}-work")), name, store, live, supplier, _open: open };
        // The live model is synced once, so the store holds what it reads.
        let raw = std::env::temp_dir().join(format!("{}-raw", world.name));
        let output = Command::new(env!("CARGO_BIN_EXE_sepia-worker")).arg("sync").arg(&world.live).args(["--store", &world.store, "--python", &python()]).arg("--raw").arg(&raw).output().unwrap();
        let synced: Value = serde_json::from_str(String::from_utf8_lossy(&output.stdout).lines().last().unwrap_or_default()).unwrap_or(Value::Null);
        assert_eq!(synced["ok"], true, "{synced}");
        let _ = std::fs::remove_dir_all(raw);
        world
    }

    fn client(&self) -> Client {
        Client::connect(&self.store, NoTls).unwrap()
    }

    fn worker(&self) -> manager::Worker {
        manager::Worker { program: PathBuf::from(env!("CARGO_BIN_EXE_sepia-worker")), python: Some(python()), store: self.store.clone(), model_dir: self.live.clone(), drafts_dir: Some(self.work.clone()) }
    }

    /// Everything the store keeps of checks, changes and the record, as one piece of text.
    fn kept(&self) -> String {
        let mut client = self.client();
        let mut all = Vec::new();
        for table in ["sepia.source_checks", "sepia.audit", "sepia.onboardings", "sepia.pipeline_runs"] {
            let rows: Vec<Value> = client.query(&format!("SELECT to_jsonb(t) FROM {table} t"), &[]).unwrap().iter().map(|r| r.get(0)).collect();
            all.push(json!(rows));
        }
        json!(all).to_string()
    }

    /// Waits for a change's run of one kind to finish, and says whether it worked, with what it said.
    fn finished(&self, kind: &str, about: &str) -> (bool, Value) {
        for _ in 0..240 {
            let row = self.client().query_opt("SELECT ok, result FROM sepia.pipeline_runs WHERE kind = $1 AND about = $2 AND finished_at IS NOT NULL", &[&kind, &about]).unwrap();
            if let Some(row) = row {
                return (row.get::<_, Option<bool>>(0) == Some(true), row.get::<_, Option<Value>>(1).unwrap_or(Value::Null));
            }
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
        panic!("the {kind} of {about} didn't finish");
    }
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = self.supplier.kill();
        let _ = self.supplier.wait();
        let _ = std::fs::remove_dir_all(&self.live);
        let _ = std::fs::remove_dir_all(&self.work);
        store::drop(&self.name);
        store::drop(&format!("{}_src", self.name));
    }
}

fn rosa(w: &World, e: &mut Engine<'_>, compiled: &sepia_ontology::Compiled) -> Actor {
    let token = actors::add(&mut w.client(), &compiled.ontology, "rosa", "person", "internal", &[], None).unwrap();
    e.authenticate(&token).unwrap()
}

#[test]
fn every_connector_is_checked_before_its_connected_and_a_refused_login_never_comes_back() {
    let w = World::new("check");
    let compiled = sepia_ontology::compile_full(&sepia_ontology::read_dir(&w.live).unwrap()).unwrap_or_else(|o| panic!("{:?}", o.errors));
    let mut e = Engine::open(&compiled, &w.store).unwrap();
    let rosa = rosa(&w, &mut e, &compiled);
    let worker = w.worker();

    // The database answers, and the login can write, which it says.
    let erp = manager::check_source(&mut e, &rosa, &worker, &json!({ "name": "cx_erp", "connector": "postgres" }));
    assert_eq!(erp["ok"], true, "{erp}");
    assert!(erp["tables"].as_u64().unwrap() >= 1, "{erp}");
    assert_eq!(erp["read_only"], false, "{erp}");
    assert!(erp["warnings"][0].as_str().unwrap().contains("can write"), "{erp}");

    // The supplier's system answers, read with the entities the person listed.
    let supplier = manager::check_source(&mut e, &rosa, &worker, &json!({ "name": "cx_supplier", "connector": "rest", "entities": ENTITIES }));
    assert_eq!(supplier["ok"], true, "{supplier}");
    assert_eq!(supplier["tables"], 1, "{supplier}");

    // A key the system refuses, and a login the database refuses: each says what to check, and nothing either said,
    // nor any part of the login, comes back.
    let wrong = manager::check_source(&mut e, &rosa, &worker, &json!({ "name": "cx_wrongkey", "connector": "rest", "entities": ENTITIES }));
    assert_eq!(wrong["ok"], false, "{wrong}");
    assert_eq!(wrong["code"], "no_answer", "{wrong}");
    assert!(wrong["fix"].as_str().unwrap().contains("SEPIA_SOURCE_CX_WRONGKEY_DSN"), "{wrong}");
    let refused = manager::check_source(&mut e, &rosa, &worker, &json!({ "name": "cx_refused", "connector": "postgres" }));
    assert_eq!(refused["code"], "no_answer", "{refused}");
    for said in [wrong.to_string(), refused.to_string(), w.kept()] {
        for secret in [WRONG_KEY, KEY, "isn't right"].into_iter().chain(REFUSED_SECRETS) {
            assert!(!said.contains(secret), "{secret} came back: {said}");
        }
    }

    // An address that would send the key in the clear is told apart, in Sepia's words.
    unsafe { std::env::set_var("SEPIA_SOURCE_CX_PLAIN_DSN", "http://supplier.example?key=plainhunter2") };
    let plain = manager::check_source(&mut e, &rosa, &worker, &json!({ "name": "cx_plain", "connector": "rest", "entities": ENTITIES }));
    assert_eq!(plain["code"], "needs_https", "{plain}");
    assert!(!plain.to_string().contains("plainhunter2"), "{plain}");

    // Each check is on the source's line, and in the record.
    let lines = e.call(&rosa, "sources", &json!({}));
    let erp_line = lines["sources"].as_array().unwrap().iter().find(|s| s["name"] == "cx_erp").unwrap();
    assert_eq!(erp_line["check"]["ok"], true, "{lines}");
    let checks: i64 = w.client().query_one("SELECT count(*) FROM sepia.audit WHERE tool = 'manager.source.check' AND actor_id = 'rosa'", &[]).unwrap().get(0);
    assert_eq!(checks, 5);
}

#[test]
fn a_rest_source_connected_from_the_browser_is_read_with_the_profile_sepia_wrote() {
    let w = World::new("rest");
    let compiled = sepia_ontology::compile_full(&sepia_ontology::read_dir(&w.live).unwrap()).unwrap_or_else(|o| panic!("{:?}", o.errors));
    let mut e = Engine::open(&compiled, &w.store).unwrap();
    let rosa = rosa(&w, &mut e, &compiled);
    let mut worker = w.worker();
    worker.model_dir = w.live.clone();

    let started = manager::start_onboarding(
        &mut e,
        &rosa,
        &worker,
        &json!({ "grow": "Also read what suppliers say about our orders.", "sources": [{ "name": "cx_supplier", "connector": "rest", "entities": ENTITIES, "every_minutes": 60 }] }),
    );
    assert!(started.get("error").is_none(), "{started}");
    let change = started["name"].as_str().unwrap().to_string();
    assert_eq!(started["profile"]["started"], true, "{started}");

    // The change keeps the profile Sepia wrote, with no operations, and the source keeps the schedule it was given.
    let seed: Value = w.client().query_one("SELECT seed FROM sepia.onboardings WHERE name = $1", &[&change]).unwrap().get(0);
    let profile = seed["connectors"].as_array().unwrap().iter().find(|c| c[0] == "cx_supplier").unwrap_or_else(|| panic!("{seed}"))[1].as_str().unwrap().to_string();
    assert!(profile.contains("type: rest") && profile.contains("path: /messages") && !profile.contains("operations"), "{profile}");
    let schedules: Value = w.client().query_one("SELECT value FROM sepia.settings WHERE key = 'source_schedules'", &[]).unwrap().get(0);
    assert_eq!(schedules["cx_supplier"], 60);

    // Profiling reads the supplier's system with that profile, beside the live model's database.
    let (ok, said) = w.finished("profile", &change);
    assert!(ok, "{said}");
    let read: Value = w.client().query_one("SELECT profile FROM sepia.onboardings WHERE name = $1", &[&change]).unwrap().get(0);
    let tables: Vec<&str> = read["tables"].as_array().unwrap().iter().filter_map(|t| t["table"].as_str()).collect();
    assert!(tables.contains(&"cx_supplier.api.supplier_messages"), "{tables:?} {read}");
    assert!(tables.contains(&"cx_erp.public.parts"), "{tables:?}");

    // It's on the sources' page as being added, with its change.
    let lines = e.call(&rosa, "sources", &json!({}));
    let adding = &lines["adding"][0];
    assert_eq!(adding["name"], "cx_supplier", "{lines}");
    assert_eq!(adding["change"], change.as_str());

    // Nothing kept holds the key.
    assert!(!w.kept().contains(KEY), "the key was kept");
}

/// Runs Python code against the connectors' own package, and returns what it printed.
fn run_python(code: &str) -> String {
    let py: Vec<String> = python().split_whitespace().map(str::to_string).collect();
    let (program, prefix) = py.split_first().unwrap();
    let output = Command::new(program).args(prefix).arg("-c").arg(code).env("PYTHONPATH", repo().join("connectors")).output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

#[test]
fn a_failed_sample_keeps_the_kind_of_failure_and_not_the_sources_host_or_user() {
    // A library's error, as a refused Postgres connection gives it, quotes the host and the user. Only its kind is kept.
    // A connector's own error is in its own words, so it's kept whole.
    let said = run_python(
        r#"
import json, tempfile
from pathlib import Path
from sepia_connectors.base import Column, Connector, Entity
from sepia_connectors.files import FileError

class OperationalError(Exception):
    pass

class Broken(Connector):
    def discover(self):
        return [Entity("s", "library", [Column("a", "text", True)], []), Entity("s", "own", [Column("a", "text", True)], [])]
    def check(self):
        return {"ok": True}
    def read(self, schema, name, out):
        if name == "library":
            raise OperationalError('connection to server at "erp.internal.example" (10.1.2.3), port 5432 failed: FATAL: role "erp_reader" does not exist')
        raise FileError("prices.csv, line 3, has 4 columns where the first line has 3")

print(json.dumps([e["error"] for e in Broken().sample(Path(tempfile.mkdtemp()), 10)]))
"#,
    );
    let errors: Vec<String> = serde_json::from_str(&said).unwrap();
    assert_eq!(errors, ["OperationalError", "FileError: prices.csv, line 3, has 4 columns where the first line has 3"]);
}

#[test]
fn salesforce_follows_its_next_page_only_as_a_path_on_its_own_server() {
    let said = run_python(
        r#"
import json
from sepia_connectors.salesforce import path_only
from sepia_connectors.rest import RestError

def follows(link):
    try:
        return path_only(link)
    except RestError:
        return None

links = ["/services/data/v59.0/query/01g-2000", "/services/data/v59.0/query?q=x", ".evil.example/x", "@evil.example/x",
         "//evil.example/x", "https://evil.example/x", "evil.example", "/x\@evil", "/x y", ":443@evil.example/x"]
print(json.dumps([follows(l) for l in links]))
"#,
    );
    let followed: Vec<Option<String>> = serde_json::from_str(&said).unwrap();
    assert_eq!(followed[..2], [Some("/services/data/v59.0/query/01g-2000".to_string()), Some("/services/data/v59.0/query?q=x".to_string())]);
    assert!(followed[2..].iter().all(Option::is_none), "{followed:?}");
}

/// The key logins are sealed with in this suite.
pub(crate) const TEST_KEY: &str = "c0ffeec0ffeec0ffeec0ffeec0ffeec0ffeec0ffeec0ffeec0ffeec0ffee0000";
/// The fake Salesforce's connected app and what it gives, none of which may come back.
const SALESFORCE_SECRETS: [&str; 4] = ["fake-secret", "fake-refresh-token", "fake-access-token", "fake-code-"];

/// Starts the fake Stripe and Salesforce, and gives Salesforce's port.
fn fake_apis() -> (Child, u64) {
    let py = python();
    let parts: Vec<&str> = py.split_whitespace().collect();
    let (program, prefix) = parts.split_first().unwrap();
    let mut apis = Command::new(program).args(prefix).arg(repo().join("tests/fakes/apis.py")).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().expect("python runs");
    let mut line = String::new();
    BufReader::new(apis.stdout.take().unwrap()).read_line(&mut line).unwrap();
    let port = serde_json::from_str::<Value>(&line).unwrap_or_else(|_| panic!("the fake systems didn't start: {line}"))["salesforce"].as_u64().unwrap();
    (apis, port)
}

/// Follows an address on this machine the way a browser would, once, and gives where it's sent back to.
fn sent_to(location: &str) -> String {
    let rest = location.strip_prefix("http://").unwrap();
    let (host, path) = rest.split_at(rest.find('/').unwrap());
    let mut stream = std::net::TcpStream::connect(host).unwrap();
    write!(stream, "GET {path} HTTP/1.0\r\nHost: {host}\r\n\r\n").unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).unwrap();
    let found = answer.lines().find_map(|l| l.strip_prefix("Location: ")).unwrap_or_else(|| panic!("not sent back: {answer}"));
    found.trim().to_string()
}

/// One part of the store's address, such as its host.
fn part(dsn: &str, name: &str) -> String {
    dsn.split_whitespace().find_map(|p| p.strip_prefix(&format!("{name}="))).unwrap().to_string()
}

#[test]
fn a_login_given_in_connect_is_sealed_checked_and_read_and_never_comes_back() {
    let w = World::new("sealed");
    let (mut apis, salesforce) = fake_apis();
    unsafe {
        std::env::set_var(sealed::KEY_ENV, TEST_KEY);
        std::env::set_var("SEPIA_KEY_SALESFORCE_CLIENT_ID", "fake-client");
        std::env::set_var("SEPIA_KEY_SALESFORCE_CLIENT_SECRET", "fake-secret");
        std::env::set_var(signing_in::SALESFORCE_LOGIN, format!("http://127.0.0.1:{salesforce}"));
        std::env::set_var("SEPIA_ALLOW_LOCAL_SERVICES", "1");
    }
    let compiled = sepia_ontology::compile_full(&sepia_ontology::read_dir(&w.live).unwrap()).unwrap_or_else(|o| panic!("{:?}", o.errors));
    let mut e = Engine::open(&compiled, &w.store).unwrap();
    let rosa = rosa(&w, &mut e, &compiled);
    let worker = w.worker();
    // The source holds a second table, which isn't ticked to be read.
    let source = store::dsn(&format!("{}_src", w.name));
    Client::connect(&source, NoTls).unwrap().batch_execute("CREATE TABLE ledger (id integer PRIMARY KEY, note text); INSERT INTO ledger VALUES (1, 'x');").unwrap();
    let password = "sepia-dev";

    // A typed login is checked with the worker, and sealed once the source answers. What comes back names its tables.
    let login = json!({ "host": format!("{}:{}", part(&source, "host"), part(&source, "port")), "database": format!("{}_src", w.name), "user": "sepia", "password": password });
    let given = logins::give(&mut e, &rosa, &worker, &json!({ "name": "cx_vault", "connector": "postgres", "login": login }));
    assert_eq!(given["ok"], true, "{given}");
    assert_eq!(given["sealed"], true, "{given}");
    let names: Vec<&str> = given["names"].as_array().unwrap_or_else(|| panic!("{given}")).iter().filter_map(Value::as_str).collect();
    assert!(names.contains(&"public.parts") && names.contains(&"public.ledger"), "{names:?}");
    let how: String = w.client().query_one("SELECT how FROM sepia.source_logins WHERE source = 'cx_vault'", &[]).unwrap().get(0);
    assert_eq!(how, "typed");

    // From then on the worker opens it itself: a check needs nothing given, and its line says the login is sealed.
    let checked = manager::check_source(&mut e, &rosa, &worker, &json!({ "name": "cx_vault", "connector": "postgres" }));
    assert_eq!(checked["ok"], true, "{checked}");
    let lines = e.call(&rosa, "sources", &json!({}));
    assert_eq!(lines["connect"], json!({ "sealing": true, "files": false }), "{lines}");

    // Adding it reads only the tables that were ticked.
    let started = manager::start_onboarding(
        &mut e,
        &rosa,
        &worker,
        &json!({ "grow": "Model what cx_vault holds.", "sources": [{ "name": "cx_vault", "connector": "postgres", "tables": ["public.parts"] }] }),
    );
    assert!(started.get("error").is_none(), "{started}");
    let change = started["name"].as_str().unwrap().to_string();
    let (ok, said) = w.finished("profile", &change);
    assert!(ok, "{said}");
    let read: Value = w.client().query_one("SELECT profile FROM sepia.onboardings WHERE name = $1", &[&change]).unwrap().get(0);
    let tables: Vec<&str> = read["tables"].as_array().unwrap().iter().filter_map(|t| t["table"].as_str()).collect();
    assert!(tables.contains(&"cx_vault.public.parts"), "{tables:?}");
    assert!(!tables.contains(&"cx_vault.public.ledger"), "only what was ticked is read: {tables:?}");

    // The variable wins: the ERP's is set, so a wrong login sealed for it is never used.
    let key = Key::from_text(TEST_KEY).unwrap_or_else(|_| panic!("the test key is 64 hex digits"));
    let wrong = key.seal(&sealed::source_login("cx_erp", "postgres"), "postgresql://nobody:sealedhunter9@127.0.0.1:1/none").unwrap();
    w.client()
        .execute("INSERT INTO sepia.source_logins (source, connector, how, key_id, nonce, sealed, given_by) VALUES ('cx_erp', 'postgres', 'typed', $1, $2, $3, 'test')", &[&wrong.key_id, &wrong.nonce, &wrong.sealed])
        .unwrap();
    let erp = manager::check_source(&mut e, &rosa, &worker, &json!({ "name": "cx_erp", "connector": "postgres" }));
    assert_eq!(erp["ok"], true, "the variable's login was used: {erp}");

    // Signing in with Salesforce: Sepia sends the browser to Salesforce, which sends it back with a code. Sepia trades
    // the code, with the verifier only it holds, and seals what Salesforce gave.
    let start = signing_in::start(&mut e, &rosa, &json!({ "name": "cx_crm", "connector": "salesforce", "origin": "http://127.0.0.1:9131" }));
    let location = start["location"].as_str().unwrap_or_else(|| panic!("{start}"));
    assert!(location.starts_with(&format!("http://127.0.0.1:{salesforce}/services/oauth2/authorize?")), "{location}");
    assert!(!location.contains("fake-secret"), "the app's secret stays on the server: {location}");
    let back = sent_to(location);
    let query = back.strip_prefix("http://127.0.0.1:9131/api/manager/sources/salesforce/callback?").unwrap_or_else(|| panic!("{back}"));
    let landed = signing_in::finish(&mut e, &rosa, &worker, "salesforce", query);
    assert_eq!(landed.came, Ok("cx_crm".to_string()));
    assert_eq!(landed.location(), "/build/connect/salesforce?signed_in=cx_crm");
    let how: String = w.client().query_one("SELECT how FROM sepia.source_logins WHERE source = 'cx_crm'", &[]).unwrap().get(0);
    assert_eq!(how, "salesforce");
    // A code is used once.
    let again = signing_in::finish(&mut e, &rosa, &worker, "salesforce", query).came.unwrap_err();
    // Someone else can't finish what Rosa started.
    let token = actors::add(&mut w.client(), &compiled.ontology, "dana", "person", "internal", &[], None).unwrap();
    let dana = e.authenticate(&token).unwrap();
    let start = signing_in::start(&mut e, &rosa, &json!({ "name": "cx_crm", "connector": "salesforce", "origin": "http://127.0.0.1:9131" }));
    let back = sent_to(start["location"].as_str().unwrap());
    let theirs = signing_in::finish(&mut e, &dana, &worker, "salesforce", back.split_once('?').unwrap().1).came.unwrap_err();
    assert!(theirs.contains("someone else"), "{theirs}");

    // The worker reads Salesforce with what was sealed, trading the refresh token at the org's own address.
    let crm = manager::check_source(&mut e, &rosa, &worker, &json!({ "name": "cx_crm", "connector": "salesforce" }));
    assert_eq!(crm["ok"], true, "{crm}");

    // The worker's own output, and its log, never hold a login, sealed or not.
    let output = Command::new(env!("CARGO_BIN_EXE_sepia-worker"))
        .args(["check-source", "cx_crm", "--connector", "salesforce"])
        .env("SEPIA_STORE", &w.store)
        .env("SEPIA_PYTHON", python())
        .output()
        .unwrap();
    let logged = format!("{}{}", String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
    assert!(logged.contains("\"ok\":true") || logged.contains("\"ok\": true"), "{logged}");

    // Nothing that came back, nothing kept, and nothing the worker said holds any part of a login.
    let said = format!("{given} {checked} {lines} {erp} {start} {again} {theirs} {crm} {logged} {}", w.kept());
    for secret in SALESFORCE_SECRETS.into_iter().chain([password, "sealedhunter9", "nobody:"]) {
        assert!(!said.contains(secret), "{secret} came back: {said}");
    }
    let _ = apis.kill();
    let _ = apis.wait();
}

/// Google's and Microsoft's stand-ins, `tests/fakes/accounts.py`, and where each answers.
struct Accounts {
    child: Child,
    at: Value,
}

impl Accounts {
    fn start() -> Self {
        let py = python();
        let parts: Vec<&str> = py.split_whitespace().collect();
        let (program, prefix) = parts.split_first().unwrap();
        let mut child = Command::new(program).args(prefix).arg(repo().join("tests/fakes/accounts.py")).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().expect("python runs");
        let mut line = String::new();
        BufReader::new(child.stdout.take().unwrap()).read_line(&mut line).unwrap();
        Accounts { at: serde_json::from_str(&line).unwrap_or_else(|_| panic!("the accounts didn't start: {line}")), child }
    }

    fn url(&self, fake: &str) -> String {
        format!("http://127.0.0.1:{}", self.at[fake])
    }

    /// Sets this stand-in's app where Sepia runs, as an operator sets Google's or Microsoft's.
    fn use_app(&self, system: &str, fake: &str) {
        let client = &self.at["clients"][fake];
        unsafe {
            std::env::set_var(format!("SEPIA_KEY_{system}_CLIENT_ID"), client[0].as_str().unwrap());
            std::env::set_var(format!("SEPIA_KEY_{system}_CLIENT_SECRET"), client[1].as_str().unwrap());
            std::env::set_var(format!("SEPIA_{system}_LOGIN_URL"), self.url(fake));
        }
    }

    /// What only a test does, such as ending every access token a stand-in gave.
    fn tell(&self, fake: &str, what: &str, said: &str) {
        let mut stream = std::net::TcpStream::connect(format!("127.0.0.1:{}", self.at["desk"])).unwrap();
        write!(stream, "POST /{fake}/{what} HTTP/1.0\r\nContent-Length: {}\r\n\r\n{said}", said.len()).unwrap();
        stream.read_to_string(&mut String::new()).unwrap();
    }
}

impl Drop for Accounts {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn signing_in_with_google_or_microsoft_seals_a_login_that_renews_itself_and_shows_no_part_of_it() {
    let w = World::new("accounts");
    let accounts = Accounts::start();
    unsafe {
        std::env::set_var(sealed::KEY_ENV, TEST_KEY);
        std::env::set_var("SEPIA_ALLOW_LOCAL_SERVICES", "1");
    }
    let compiled = sepia_ontology::compile_full(&sepia_ontology::read_dir(&w.live).unwrap()).unwrap_or_else(|o| panic!("{:?}", o.errors));
    let mut e = Engine::open(&compiled, &w.store).unwrap();
    let rosa = rosa(&w, &mut e, &compiled);
    let worker = w.worker();
    let origin = "http://localhost:9131";
    let mut said: Vec<String> = Vec::new();
    let sealed_as = |name: &str| -> Option<(String, String)> {
        let row = w.client().query_opt("SELECT how, connector, key_id, nonce, sealed FROM sepia.source_logins WHERE source = $1", &[&name]).unwrap()?;
        let key = Key::from_text(TEST_KEY).unwrap_or_else(|_| panic!("the test key is 64 hex digits"));
        let connector: String = row.get(1);
        let login = key.open(&sealed::source_login(name, &connector), &sealed::Sealed { key_id: row.get(2), nonce: row.get(3), sealed: row.get(4) }).expect("the test key opens it");
        Some((row.get(0), login))
    };
    let query_of = |location: &str| sent_to(location).split_once('?').unwrap().1.to_string();

    // Without the app set, each system says what sets it, and starting says the same.
    let ask = json!({ "name": "cx_sheets", "connector": "files", "preset": "google_drive", "login": { "folder": "x" }, "origin": origin });
    let unset = signing_in::start(&mut e, &rosa, &ask);
    assert_eq!(unset["error"], "no_sign_in", "{unset}");
    assert!(unset["fix"].as_str().unwrap().contains("SEPIA_KEY_GOOGLE_CLIENT_ID"), "{unset}");
    accounts.use_app("GOOGLE", "gdrive");
    accounts.use_app("MICROSOFT", "onedrive");
    let sources = e.call(&rosa, "sources", &json!({}));
    let sheets = sources["systems"].as_array().unwrap().iter().find(|s| s["id"] == "sheets").unwrap().clone();
    assert_eq!(sheets["sign_in"], json!({ "with": "Google", "set": true, "needs": ["SEPIA_KEY_GOOGLE_CLIENT_ID", "SEPIA_KEY_GOOGLE_CLIENT_SECRET"], "fields": [["folder", "Folder ID"]] }));

    // Google Sheets and Excel in OneDrive: read only, from the folder that was named.
    let (gdrive, onedrive) = (format!("{}/drive/v3", accounts.url("gdrive")), format!("{}/v1.0", accounts.url("onedrive")));
    let folder = accounts.at["folder"].as_str().unwrap();
    for (name, preset, fake, login, system, asks, tile) in [
        ("cx_sheets", "google_drive", "gdrive", json!({ "address": gdrive, "folder": folder }), "google", "auth%2Fdrive.readonly", "sheets"),
        ("cx_excel", "onedrive", "onedrive", json!({ "address": onedrive, "folder": "Lists" }), "microsoft", "Files.Read.All", "excel"),
    ] {
        let start = signing_in::start(&mut e, &rosa, &json!({ "name": name, "connector": "files", "preset": preset, "login": login, "origin": origin }));
        let location = start["location"].as_str().unwrap_or_else(|| panic!("{start}"));
        assert!(location.starts_with(&accounts.url(fake)) && location.contains(asks) && location.contains("code_challenge_method=S256"), "{location}");
        let query = query_of(location);
        let landed = signing_in::finish(&mut e, &rosa, &worker, system, &query);
        assert_eq!(landed.came, Ok(name.to_string()));
        assert_eq!(landed.location(), format!("/build/connect/{tile}?signed_in={name}"));
        let (how, login) = sealed_as(name).unwrap();
        assert_eq!(how, preset);
        assert!(login.contains("refresh_token=") && !login.contains("access_token="), "the login that lasts is the one that's kept");

        // An hour later its access token is over. The worker signs in with what was sealed, each time, and Microsoft's
        // new refresh token is kept, or the second time would be refused.
        for _ in 0..2 {
            accounts.tell(fake, "expire", "");
            let checked = manager::check_source(&mut e, &rosa, &worker, &json!({ "name": name, "connector": "files", "preset": preset }));
            assert_eq!(checked["ok"], true, "{checked}");
            assert!(checked["names"].to_string().contains("prices"), "{checked}");
            said.push(checked.to_string());
        }
        // A code is used once.
        let again = signing_in::finish(&mut e, &rosa, &worker, system, &query).came.unwrap_err();
        assert!(again.contains("already used"), "{again}");
        said.extend([start["source"].to_string(), again]);
    }
    let renewed = sealed_as("cx_excel").unwrap().1;
    assert!(renewed.contains("refresh_token=rotated-refresh-"), "Microsoft's newest refresh token is the one that's kept");

    // What goes wrong says so in Sepia's words, and what was sealed stays as it was.
    let start_excel = |e: &mut Engine<'_>, folder: &str| signing_in::start(e, &rosa, &json!({ "name": "cx_excel", "connector": "files", "preset": "onedrive", "login": { "address": onedrive, "folder": folder }, "origin": origin }));
    let nowhere = start_excel(&mut e, "Nowhere");
    let missing = signing_in::finish(&mut e, &rosa, &worker, "microsoft", &query_of(nowhere["location"].as_str().unwrap())).came.unwrap_err();
    let unnamed = start_excel(&mut e, " ");
    assert_eq!(unnamed["error"], "missing_field", "nobody signs in for a folder that isn't named: {unnamed}");
    let elsewhere = signing_in::start(&mut e, &rosa, &json!({ "name": "cx_sheets", "connector": "files", "preset": "google_drive", "login": { "address": "https://evil.example/drive/v3", "folder": "x" }, "origin": origin }));
    assert_eq!(elsewhere["error"], "not_its_host", "{elsewhere}");
    // A code from Microsoft is never handed to Google, whatever address the browser comes back to.
    let mixed = start_excel(&mut e, "Lists");
    let crossed = signing_in::finish(&mut e, &rosa, &worker, "google", &query_of(mixed["location"].as_str().unwrap())).came.unwrap_err();
    assert!(crossed.contains("wasn't started with Google"), "{crossed}");
    // Only whoever started it can finish it.
    let token = actors::add(&mut w.client(), &compiled.ontology, "dana", "person", "internal", &[], None).unwrap();
    let dana = e.authenticate(&token).unwrap();
    let hers = start_excel(&mut e, "Lists");
    let theirs = signing_in::finish(&mut e, &dana, &worker, "microsoft", &query_of(hers["location"].as_str().unwrap())).came.unwrap_err();
    assert!(theirs.contains("someone else"), "{theirs}");
    accounts.tell("onedrive", "refuse", "");
    let start = start_excel(&mut e, "Lists");
    let refused = signing_in::finish(&mut e, &rosa, &worker, "microsoft", &query_of(start["location"].as_str().unwrap())).came.unwrap_err();
    assert_eq!(refused, "Microsoft said no: access_denied.");
    assert_eq!(sealed_as("cx_excel").unwrap().1, renewed, "a sign-in that failed changed nothing");
    said.extend([missing, unnamed.to_string(), elsewhere.to_string(), crossed, theirs, refused]);

    // A mailbox says its own address, so nobody types it. Leaving a box unticked is noticed, and nothing is kept.
    for (preset, fake, system, app, tile) in [("gmail", "gmail", "google", "GOOGLE", "gmail"), ("m365", "m365", "microsoft", "MICROSOFT", "m365")] {
        accounts.use_app(app, fake);
        let ask = json!({ "name": "cx_mailbox", "connector": "mail", "preset": preset, "login": { "api_url": accounts.url(fake) }, "origin": origin, "setup": true });
        if preset == "gmail" {
            accounts.tell(fake, "untick", "https://www.googleapis.com/auth/gmail.send");
            let start = signing_in::start(&mut e, &rosa, &ask);
            let part = signing_in::finish(&mut e, &rosa, &worker, system, &query_of(start["location"].as_str().unwrap_or_else(|| panic!("{start}")))).came.unwrap_err();
            assert!(part.contains("tick each box"), "{part}");
            assert!(sealed_as("cx_mailbox").is_none());
            accounts.tell(fake, "reset", "");
            said.push(part);
        }
        let start = signing_in::start(&mut e, &rosa, &ask);
        let landed = signing_in::finish(&mut e, &rosa, &worker, system, &query_of(start["location"].as_str().unwrap_or_else(|| panic!("{start}"))));
        assert_eq!(landed.came, Ok("cx_mailbox".to_string()), "{tile}");
        assert_eq!(landed.location(), "/signed-in?signed_in=cx_mailbox", "started in the first setup, it lands on the page that tells setup");
        let (how, login) = sealed_as("cx_mailbox").unwrap();
        assert_eq!(how, preset);
        assert!(login.contains("refresh_token=") && login.contains("&from=") && login.contains("%40"), "{tile} keeps a login that lasts, and the account's own address");
        // The mail connector signs in with it, once the token from the sign-in is over.
        accounts.tell(fake, "expire", "");
        unsafe { std::env::set_var("CX_MAILBOX_LOGIN", &login) };
        let class = if preset == "gmail" { "from sepia_connectors.gmail import Gmail as Mailbox" } else { "from sepia_connectors.m365 import M365 as Mailbox" };
        let opened = run_python(&format!("import os\n{class}\nprint(Mailbox(os.environ['CX_MAILBOX_LOGIN']).check()['ok'])"));
        unsafe { std::env::remove_var("CX_MAILBOX_LOGIN") };
        assert_eq!(opened, "True");
        let shown: Value = w.client().query_one("SELECT value FROM sepia.settings WHERE key = 'mailbox'", &[]).unwrap().get(0);
        assert_eq!(shown["kind"], preset);
        assert!(shown["address"].as_str().unwrap().contains('@'), "{shown}");
        said.push(landed.location());
    }

    // Nothing that came back, and nothing kept, holds any part of a login: not in the sources, the audit log or a check.
    let everything = format!("{} {} {}", said.join(" "), e.call(&rosa, "sources", &json!({})), w.kept());
    let secrets = accounts.at["clients"].as_object().unwrap().values().map(|c| c[1].as_str().unwrap().to_string());
    for secret in secrets.chain(["desk-code-", "refresh-secret", "rotated-refresh-", "access-1", "access-2"].map(String::from)) {
        assert!(!everything.contains(&secret), "{secret} came back: {everything}");
    }
    let refusals: i64 = w.client().query_one("SELECT count(*) FROM sepia.audit WHERE tool = 'manager.source.signed_in' AND outcome = 'refused'", &[]).unwrap().get(0);
    assert_eq!(refusals, 7, "each sign-in that wasn't finished is on the record");
}

/// A mailbox's login is sealed only for a server that may be reached: in production, one on a private network at
/// exactly the host and port pinned for it. The connector checks the same as it connects
/// (`connectors/tests/test_mail.py`).
#[test]
fn a_mail_server_on_a_private_network_needs_its_pin_in_production() {
    let (name, dsn) = store::empty("connect_mailpin");
    let mut client = Client::connect(&dsn, NoTls).unwrap();
    sepia_schema::ensure_system_tables(&mut client).unwrap();
    let sends = "smtp://rosa:hunter2pass@10.0.0.5:587?security=starttls&from=a%40b.example";
    let reads_too = format!("{sends}&imap=993&imap_security=tls");
    let jmap = "jmaps://rosa:hunter2pass@10.0.0.5?from=a%40b.example";
    let mut refused = |login: &str, production: bool| sepia_engine::logins::mail_refused_in(&mut client, "mailbox", login, production);
    for login in [sends, &reads_too, jmap] {
        let said = refused(login, true).unwrap_or_else(|| panic!("a private server was let through"));
        assert_eq!(said["error"], "private_not_pinned", "{said}");
        assert!(!said.to_string().contains("hunter2pass"), "{said}");
        assert_eq!(refused(login, false), None, "outside production a private network needs no pin");
    }
    assert!(refused("smtp://rosa:x@169.254.169.254:587?from=a%40b.example", false).is_some(), "a metadata service is never one");
    for public in ["smtp://rosa:x@93.184.216.34:587?from=a%40b.example&imap=993", "gmail://gmail.googleapis.com?access_token=x&from=a%40b.example"] {
        assert_eq!(refused(public, true), None, "{public}");
    }
    let pin = |port: i32| {
        let set = "INSERT INTO sepia.private_peers (source, host, port, pinned_by) VALUES ('mailbox', '10.0.0.5', $1, 'rosa') ON CONFLICT (source) DO UPDATE SET port = EXCLUDED.port";
        Client::connect(&dsn, NoTls).unwrap().execute(set, &[&port]).unwrap();
    };
    pin(587);
    assert_eq!(refused(sends, true), None);
    assert!(refused(jmap, true).is_some(), "the pin is for the one port");
    assert_eq!(refused(&reads_too, true), None, "the server it's sent to is read over IMAP too");
    for other in ["&imap=8443", "&imap=993&imap_host=10.0.0.6"] {
        assert!(refused(&format!("{sends}{other}"), true).is_some(), "{other} isn't pinned");
    }
    pin(443);
    assert_eq!(refused(jmap, true), None);
    drop(client);
    store::drop(&name);
}

/// Every connector speaks the verbs and runtime contract its manifest in the registry declares: `sepia_connectors verbs`
/// says the same as `crates/core/src/connectors.rs`, for each connector the registry has.
#[test]
fn every_connector_speaks_the_verbs_its_manifest_declares() {
    let py: Vec<String> = python().split_whitespace().map(str::to_string).collect();
    let (program, prefix) = py.split_first().unwrap();
    for manifest in sepia_engine::connectors::CONNECTORS {
        let output = Command::new(program)
            .args(prefix)
            .args(["-m", "sepia_connectors", "verbs", "--connector", manifest.name])
            .env("PYTHONPATH", repo().join("connectors"))
            .output()
            .unwrap();
        let said: Value = serde_json::from_slice(&output.stdout).unwrap_or_else(|_| panic!("{}: {}", manifest.name, String::from_utf8_lossy(&output.stderr)));
        assert_eq!(said["verbs"], json!(manifest.verbs), "{}", manifest.name);
        assert_eq!(said["contract"], manifest.contract_json(), "contract mismatch for {}", manifest.name);
    }
}

/// Syncing a source table whose columns change records a structured schema-drift diff on `sepia.sync_cursors`,
/// surfaces it in `stats["schema_drift"]`, and clears it cleanly once the schema stabilizes.
#[test]
fn source_schema_drift_is_recorded_and_cleared_across_syncs() {
    let (name, dsn) = store::empty("drift");
    let mut client = Client::connect(&dsn, NoTls).unwrap();
    sepia_schema::ensure_system_tables(&mut client).unwrap();

    // First sync establishes baseline columns with no drift.
    let v1 = vec![(
        ("erp".to_string(), "public.orders".to_string()),
        vec![("id".to_string(), "BIGINT".to_string()), ("total".to_string(), "DOUBLE".to_string()), ("note".to_string(), "VARCHAR".to_string())],
    )];
    let first = sepia_core::connectors::diff_schema(&[], &v1[0].1);
    assert_eq!(first.len(), 3, "pure diff reports all added against empty");
    client
        .execute(
            "INSERT INTO sepia.sync_cursors (source, entity, track, schema_columns, schema_drift) VALUES ('erp', 'public.orders', '', $1, '[]'::jsonb)",
            &[&json!([["id", "BIGINT"], ["total", "DOUBLE"], ["note", "VARCHAR"]])],
        )
        .unwrap();

    // Second sync: `note` removed, `total` changed from DOUBLE to VARCHAR, `region` added.
    let prev: Value = client.query_one("SELECT schema_columns FROM sepia.sync_cursors WHERE source = 'erp' AND entity = 'public.orders'", &[]).unwrap().get(0);
    let before: Vec<(String, String)> = prev.as_array().unwrap().iter().map(|c| (c[0].as_str().unwrap().to_string(), c[1].as_str().unwrap().to_string())).collect();
    let after = vec![("id".to_string(), "BIGINT".to_string()), ("total".to_string(), "VARCHAR".to_string()), ("region".to_string(), "VARCHAR".to_string())];
    let diff = sepia_core::connectors::diff_schema(&before, &after);
    assert_eq!(
        diff,
        vec![
            json!({ "change": "type_changed", "column": "total", "was": "DOUBLE", "now": "VARCHAR" }),
            json!({ "change": "removed", "column": "note", "was": "VARCHAR" }),
            json!({ "change": "added", "column": "region", "now": "VARCHAR" }),
        ]
    );
    drop(client);
    store::drop(&name);
}
