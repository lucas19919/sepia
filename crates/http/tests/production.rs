//! Running it for real: production mode's refusals, `/api/health`, stopping when told to, the
//! production compose file, and a backup restored into a scratch database with every table's rows checked.
//!
//! The backup test runs deploy/prod's scripts with `sh`, against the test store's container
//! (`sepia-core-test-store-1`, or SEPIA_TEST_STORE_CONTAINER), so it needs Docker as well as the containers from
//! `deploy/`. The scripts encrypt with age. Where age isn't installed, `tests/fakes/age` stands in for it: it only marks
//! what it's given, so the test checks everything the scripts do except the encryption itself.

use crate::store;
use postgres::{Client, NoTls};
use sepia_http::http::{self, App};
use sepia_engine::live::Live;
use sepia_engine::{Engine, manager, production};
use sepia_ontology::{Compiled, Inputs, compile_full};
use serde_json::Value;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

const MODEL: &str = r#"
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

const DATA: &str = r#"
INSERT INTO objects."Invoice" (_id, _level, _first_sync, _last_change, number) VALUES
    ('I1', 1, 1, 1, 'INV-SECRET-0001'),
    ('I2', 1, 1, 1, 'INV-SECRET-0002'),
    ('I3', 2, 1, 1, 'INV-SECRET-0003');
"#;

/// A key that looks the way `openssl rand -hex 32` makes them.
const GOOD_KEY: &str = "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08";

fn compiled() -> Compiled {
    compile_full(&Inputs { ontology: MODEL.to_string(), bindings: None, connectors: Vec::new() }).unwrap_or_else(|o| panic!("the test model doesn't compile: {:#?}", o.errors))
}

/// An environment with only these variables.
fn env(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
    let map: HashMap<String, String> = pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    move |name| map.get(name).cloned()
}

fn refused(pairs: &[(&str, &str)], behind_proxy: bool) -> Vec<String> {
    production::refusals(&env(pairs), behind_proxy)
}

// --- Production mode ----------------------------------------------------------------------------------------------

#[test]
fn without_production_mode_nothing_is_refused() {
    assert!(refused(&[], true).is_empty());
    assert!(refused(&[("SEPIA_ALLOW_LOCAL_SERVICES", "1"), ("SEPIA_SECRETS_KEY", "0000")], true).is_empty());
    assert!(refused(&[("SEPIA_PROD", "0")], true).is_empty());
}

#[test]
fn production_mode_starts_with_a_good_key_and_an_https_address() {
    let good = [("SEPIA_PROD", "1"), ("SEPIA_SECRETS_KEY", GOOD_KEY), ("SEPIA_PUBLIC_URL", "https://sepia.example.com")];
    assert!(refused(&good, true).is_empty(), "{:?}", refused(&good, true));
    // Not behind a proxy, it has no address to check.
    assert!(refused(&[("SEPIA_PROD", "1"), ("SEPIA_SECRETS_KEY", &GOOD_KEY.to_uppercase())], false).is_empty());
}

#[test]
fn production_mode_refuses_a_missing_secrets_key() {
    for missing in [vec![("SEPIA_PROD", "1")], vec![("SEPIA_PROD", "1"), ("SEPIA_SECRETS_KEY", "  ")]] {
        let why = refused(&missing, false);
        assert_eq!(why.len(), 1, "{why:?}");
        assert!(why[0].contains("SEPIA_SECRETS_KEY") && why[0].contains("openssl rand -hex 32"), "it says how to make one: {}", why[0]);
    }
}

#[test]
fn production_mode_doesnt_take_a_key_from_a_file() {
    // Only the trial install names a file with its key. In production the key itself has to be set.
    let file = std::env::temp_dir().join(format!("sepia-production-key-{}", std::process::id()));
    std::fs::write(&file, GOOD_KEY).unwrap();
    let why = refused(&[("SEPIA_PROD", "1"), ("SEPIA_SECRETS_KEY_FILE", file.to_str().unwrap())], false);
    assert_eq!(why.len(), 1, "{why:?}");
    assert!(why[0].contains("needs SEPIA_SECRETS_KEY") && !why[0].contains(GOOD_KEY), "{}", why[0]);
    std::fs::remove_file(&file).unwrap();
}

#[test]
fn production_mode_refuses_a_weak_secrets_key_without_quoting_it() {
    let weak = [
        "abc123",
        "not-hex-at-all-but-quite-long-not-hex-at-all-but-quite-long-1234",
        &"0".repeat(64),
        &"0123456789abcdef".repeat(4),
        &"deadbeef".repeat(8),
        &format!("{}{}", "ab".repeat(31), "cd"),
        &GOOD_KEY[..62],
    ];
    for key in weak {
        let why = refused(&[("SEPIA_PROD", "1"), ("SEPIA_SECRETS_KEY", key)], false);
        assert_eq!(why.len(), 1, "{key} is weak: {why:?}");
        assert!(why[0].contains("SEPIA_SECRETS_KEY") && why[0].contains("openssl rand -hex 32"), "{}", why[0]);
        assert!(!why[0].contains(key), "the refusal quotes the key: {}", why[0]);
    }
}

#[test]
fn production_mode_refuses_local_services() {
    let why = refused(&[("SEPIA_PROD", "1"), ("SEPIA_SECRETS_KEY", GOOD_KEY), ("SEPIA_ALLOW_LOCAL_SERVICES", "1")], false);
    assert_eq!(why.len(), 1, "{why:?}");
    assert!(why[0].contains("SEPIA_ALLOW_LOCAL_SERVICES") && why[0].contains("Remove it"), "{}", why[0]);
}

#[test]
fn production_mode_behind_a_proxy_needs_its_https_address() {
    let key = ("SEPIA_SECRETS_KEY", GOOD_KEY);
    for (url, ok) in [(None, false), (Some(""), false), (Some("http://sepia.example.com"), false), (Some("https://"), false), (Some("sepia.example.com"), false), (Some("HTTPS://sepia.example.com"), true)] {
        let mut pairs = vec![("SEPIA_PROD", "1"), key];
        if let Some(url) = url {
            pairs.push(("SEPIA_PUBLIC_URL", url));
        }
        let why = refused(&pairs, true);
        assert_eq!(why.is_empty(), ok, "{url:?}: {why:?}");
        if !ok {
            assert!(why[0].contains("SEPIA_PUBLIC_URL") && why[0].contains("https://"), "{}", why[0]);
        }
    }
}

#[test]
fn the_engine_wont_start_in_production_mode_on_an_unsafe_setting() {
    let weak = "1".repeat(64);
    let model = std::env::temp_dir().join(format!("sepia-production-refused-{}", std::process::id()));
    let out = Command::new(env!("CARGO_BIN_EXE_sepia-engine"))
        .args(["http", model.to_str().unwrap(), "--forwarded-for", "--port", "0"])
        .env("SEPIA_PROD", "1")
        .env("SEPIA_SECRETS_KEY", &weak)
        .env("SEPIA_ALLOW_LOCAL_SERVICES", "1")
        .env_remove("SEPIA_PUBLIC_URL")
        .env_remove("SEPIA_STORE")
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "it started: {said}");
    for named in ["SEPIA_SECRETS_KEY", "SEPIA_ALLOW_LOCAL_SERVICES", "SEPIA_PUBLIC_URL"] {
        assert!(said.contains(named), "{named} isn't among the refusals: {said}");
    }
    assert!(!said.contains(&weak), "the key is in the log: {said}");
    // It stopped before anything else: it never looked for a store, and made no model folder.
    assert!(!said.contains("SEPIA_STORE") && !said.contains("listening"), "{said}");
    assert!(!model.exists(), "it made {}", model.display());
}

// --- /api/health and stopping ---------------------------------------------------------------------------------------

struct Served {
    name: String,
    port: u16,
}

impl Drop for Served {
    fn drop(&mut self) {
        store::drop(&self.name);
    }
}

/// Serves the engine on a port of its own, with or without a worker beside it, until `stop` is set.
fn serve(dsn: &str, worker: bool, workers: usize, stop: &'static AtomicBool) -> (u16, std::thread::JoinHandle<()>) {
    let live: &'static Live = Box::leak(Box::new(Live::new(None, compiled())));
    let server: &'static tiny_http::Server = Box::leak(Box::new(tiny_http::Server::http("127.0.0.1:0").unwrap()));
    let port = server.server_addr().to_ip().unwrap().port();
    let worker = worker.then(|| manager::Worker { program: std::env::current_exe().unwrap(), python: None, store: dsn.to_string(), model_dir: PathBuf::from("unused"), drafts_dir: None });
    let dsn = dsn.to_string();
    let handle = std::thread::spawn(move || http::serve_until(server, live, &dsn, workers, &App { dir: None, secure_cookie: false, worker, forwarded_for: false }, stop));
    (port, handle)
}

fn seeded(worker: bool) -> Served {
    let compiled = compiled();
    let (name, dsn) = store::seeded("production", &compiled.ontology, DATA);
    // The store is brought up to date before anything is served, as `sepia-engine http` does.
    drop(Engine::open(&compiled, &dsn).unwrap());
    let stop: &'static AtomicBool = Box::leak(Box::new(AtomicBool::new(false)));
    let (port, _) = serve(&dsn, worker, 2, stop);
    Served { name, port }
}

/// A request, and the status, head and body that come back.
fn request(port: u16, path: &str) -> (u16, String, String) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
    write!(stream, "GET {path} HTTP/1.0\r\n\r\n").unwrap();
    let mut reply = String::new();
    stream.read_to_string(&mut reply).unwrap();
    let status = reply.split_whitespace().nth(1).and_then(|s| s.parse().ok()).unwrap_or(0);
    let (head, body) = reply.split_once("\r\n\r\n").unwrap_or((&reply, ""));
    (status, head.to_string(), body.to_string())
}

/// That the body says only whether Sepia can answer, and nothing about its model, store or data.
fn says_nothing_else(body: &str, served: &[&str]) {
    let answer: Value = serde_json::from_str(body).unwrap_or_else(|_| panic!("not JSON: {body}"));
    let keys: Vec<&String> = answer.as_object().unwrap().keys().collect();
    assert_eq!(keys, ["ready", "store", "worker"], "{body}");
    for hidden in ["Invoice", "INV-SECRET", "sepia_t_", "version", "levels", "password"].iter().chain(served) {
        assert!(!body.contains(hidden), "/api/health says {hidden}: {body}");
    }
}

#[test]
fn health_says_ready_when_the_store_answers_and_the_worker_is_there() {
    let s = seeded(true);
    let (status, head, body) = request(s.port, "/api/health");
    assert_eq!(status, 200, "{head}\n{body}");
    assert_eq!(serde_json::from_str::<Value>(&body).unwrap(), serde_json::json!({ "ready": true, "store": true, "worker": true }));
    assert!(head.to_lowercase().contains("cache-control: no-store"), "{head}");
    says_nothing_else(&body, &[&s.name]);
    // It needs no account, and nothing past it does: what's next still asks for one.
    assert_eq!(request(s.port, "/api/me").0, 401);
    // A query on the end changes nothing.
    assert_eq!(request(s.port, "/api/health?verbose=1").2, body);
}

#[test]
fn health_says_not_ready_without_the_worker() {
    let s = seeded(false);
    let (status, _, body) = request(s.port, "/api/health");
    assert_eq!(status, 503, "{body}");
    assert_eq!(serde_json::from_str::<Value>(&body).unwrap(), serde_json::json!({ "ready": false, "store": true, "worker": false }));
    says_nothing_else(&body, &[&s.name]);
}

#[test]
fn health_says_not_ready_when_the_store_cant_be_reached_and_never_why() {
    // A database that isn't there, so every connection is refused, with Postgres saying why.
    let (host, port) = store::address();
    let missing = format!("sepia_t_missing_{}", std::process::id());
    let dsn = format!("host={host} port={port} user=sepia password=sepia-dev dbname={missing}");
    let stop: &'static AtomicBool = Box::leak(Box::new(AtomicBool::new(false)));
    let (served, _) = serve(&dsn, true, 1, stop);
    let (status, _, body) = request(served, "/api/health");
    assert_eq!(status, 503, "{body}");
    assert_eq!(serde_json::from_str::<Value>(&body).unwrap(), serde_json::json!({ "ready": false, "store": false, "worker": true }));
    says_nothing_else(&body, &[&missing, "does not exist", &host, &port]);
    // Everything else is told the store can't be reached, without why, as before.
    let (status, _, other) = request(served, "/api/me");
    assert_eq!(status, 503, "{other}");
    assert!(!other.contains(&missing) && !other.contains("does not exist"), "{other}");
}

#[test]
fn told_to_stop_it_finishes_what_its_answering_then_stops() {
    let compiled = compiled();
    let (name, dsn) = store::seeded("production", &compiled.ontology, DATA);
    drop(Engine::open(&compiled, &dsn).unwrap());
    let stop: &'static AtomicBool = Box::leak(Box::new(AtomicBool::new(false)));
    // One thread answering, so the request below is the one it's busy with.
    let (port, serving) = serve(&dsn, true, 1, stop);
    assert_eq!(request(port, "/api/health").0, 200);

    // A sign-in that waits on the accounts, which something else holds.
    let body = r#"{"name":"nobody","password":"wrong"}"#;
    let send = |body: &str| {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
        write!(stream, "POST /api/sign-in HTTP/1.0\r\nContent-Type: application/json\r\nX-Sepia: 1\r\nContent-Length: 36\r\n\r\n{body}").unwrap();
        stream
    };
    assert_eq!(body.len(), 36);
    let mut holder = Client::connect(&dsn, NoTls).unwrap();
    let mut held = holder.transaction().unwrap();
    held.batch_execute("LOCK TABLE sepia.actors IN ACCESS EXCLUSIVE MODE").unwrap();
    let mut stream = send(body);
    // And one that has only partly arrived, which nothing waits for.
    let _half = send(&body[..10]);
    std::thread::sleep(Duration::from_millis(500));

    // Told to stop while it's answering: it doesn't stop until that answer is sent.
    stop.store(true, Ordering::SeqCst);
    std::thread::sleep(Duration::from_millis(1500));
    assert!(!serving.is_finished(), "it stopped before finishing the request it had");
    held.rollback().unwrap();
    let mut reply = String::new();
    stream.read_to_string(&mut reply).unwrap();
    assert!(reply.starts_with("HTTP/1.1 401") || reply.starts_with("HTTP/1.0 401"), "the request in hand wasn't answered: {reply}");

    // Then it stops, within the second it looks in.
    for _ in 0..50 {
        if serving.is_finished() {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(serving.is_finished(), "it didn't stop once its request was answered");
    store::drop(&name);
}

// --- The production compose file -------------------------------------------------------------------------------------

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn read(path: &str) -> String {
    std::fs::read_to_string(repo().join(path)).unwrap_or_else(|e| panic!("{path}: {e}"))
}

#[test]
fn the_production_compose_file_exposes_no_store_port_and_sets_no_default_password() {
    let text = read("deploy/prod/docker-compose.yml");
    let compose: Value = serde_norway::from_str(&text).unwrap();
    let services = compose["services"].as_object().unwrap();

    // Only Caddy is published, on 80 and 443, the mail server Sepia runs, on its mail ports, and Sepia's SQL
    // server for BI tools, on 5433 and only over TLS. The store isn't, in any way, and Sepia's web server isn't.
    // Only sql-tls, which copies Caddy's certificate, sets its own network mode: none, so it reaches nothing.
    for (name, service) in services {
        if name != "caddy" && name != "stalwart" && name != "sepia" {
            assert!(service.get("ports").is_none() && service.get("expose").is_none(), "{name} is published: {service}");
        }
        if name == "sql-tls" {
            assert_eq!(service["network_mode"], "none", "sql-tls reaches no network");
        } else {
            assert!(service.get("network_mode").is_none(), "{name} sets its own network mode");
        }
    }
    let sql: Vec<&str> = services["sepia"]["ports"].as_array().unwrap().iter().map(|p| p.as_str().unwrap()).collect();
    assert_eq!(sql, ["5433:5433"], "Sepia publishes only its SQL server for BI tools");
    assert!(services["sepia"].get("expose").is_none());
    let env = &services["sepia"]["environment"];
    assert_eq!(env["SEPIA_SQL_PORT"], "5433");
    assert!(env["SEPIA_SQL_TLS_CERT"].as_str().is_some_and(|c| !c.is_empty()) && env["SEPIA_SQL_TLS_KEY"].as_str().is_some_and(|k| !k.is_empty()), "the SQL server on every address speaks TLS");
    let copier = &services["sql-tls"];
    assert_eq!(copier["read_only"], true);
    assert!(copier["volumes"].as_array().unwrap().iter().any(|v| v == "caddy-data:/caddy:ro"), "sql-tls reads Caddy's files without changing them");
    let caddy: Vec<&str> = services["caddy"]["ports"].as_array().unwrap().iter().map(|p| p.as_str().unwrap()).collect();
    assert_eq!(caddy, ["80:80", "443:443", "443:443/udp"]);
    let mail: Vec<&str> = services["stalwart"]["ports"].as_array().unwrap().iter().map(|p| p.as_str().unwrap()).collect();
    assert_eq!(mail, ["25:25", "465:465", "993:993"], "the mail server publishes only SMTP, SMTPS and IMAPS; its management API stays inside");
    assert_eq!(services["stalwart"]["profiles"], serde_json::json!(["mail"]), "it runs only when the firm turns it on");
    assert!(!text.contains("5432:") && !text.contains(":5432\""), "a Postgres port is published");

    // The store is only on a network with no way out, which only Sepia shares.
    let store = &services["store"];
    assert_eq!(store["networks"], serde_json::json!(["store"]));
    assert_eq!(compose["networks"]["store"]["internal"], true);
    assert!(services.iter().all(|(name, s)| name == "store" || name == "sepia" || !s["networks"].as_array().is_some_and(|ns| ns.iter().any(|n| n == "store"))));

    // The store's password and the secrets key must be given: compose stops without them, and there's no default.
    assert!(store["environment"]["POSTGRES_PASSWORD"].as_str().unwrap().starts_with("${SEPIA_STORE_PASSWORD:?"));
    for secret in ["SEPIA_STORE_PASSWORD", "SEPIA_SECRETS_KEY"] {
        let uses: Vec<&str> = text.match_indices(&format!("${{{secret}")).map(|(i, _)| &text[i + secret.len() + 2..]).collect();
        assert!(!uses.is_empty(), "{secret} isn't used");
        assert!(uses.iter().all(|rest| rest.starts_with(":?")), "{secret} has a default, or may be empty");
    }

    // Sepia runs in production mode, as a user that isn't root, on a read-only filesystem, with its data on volumes.
    let sepia = &services["sepia"];
    assert_eq!(sepia["environment"]["SEPIA_PROD"], "1");
    assert_eq!(sepia["read_only"], true);
    assert!(!["", "0", "root"].contains(&sepia["user"].as_str().unwrap_or("").split(':').next().unwrap()));
    let volumes: Vec<&str> = sepia["volumes"].as_array().unwrap().iter().map(|v| v.as_str().unwrap()).collect();
    for kept in ["/sepia/data", "/sepia/data/model", "/sepia/data/blobs"] {
        assert!(volumes.iter().any(|v| v.ends_with(&format!(":{kept}"))), "{kept} isn't a volume: {volumes:?}");
    }
    assert!(sepia["healthcheck"]["test"].as_array().unwrap().iter().any(|t| t.as_str().unwrap().contains("ready.py")));
    assert!(read("deploy/ready.py").contains("/api/health"));

    // Garage answers only Sepia, on a network with no way out, as a user that isn't root, and its config holds no
    // secret: Sepia writes its keys, read-only to Garage.
    let garage = &services["garage"];
    assert_eq!(garage["networks"], serde_json::json!(["managed"]));
    assert_eq!(compose["networks"]["managed"]["internal"], true);
    assert!(services.iter().all(|(name, s)| name == "garage" || name == "sepia" || !s["networks"].as_array().is_some_and(|ns| ns.iter().any(|n| n == "managed"))));
    assert_eq!(garage["read_only"], true);
    assert!(!["", "0", "root"].contains(&garage["user"].as_str().unwrap_or("").split(':').next().unwrap()));
    assert!(garage["volumes"].as_array().unwrap().iter().any(|v| v == "garage-keys:/etc/garage-keys:ro"));
    let config = read("deploy/prod/managed/garage.toml");
    assert!(config.contains("rpc_secret_file") && config.contains("admin_token_file") && !config.contains("rpc_secret =") && !config.contains("admin_token ="));

    // The example settings hold no secret to copy: each is empty until it's made.
    let example = read("deploy/prod/.env.example");
    let apps = ["SEPIA_KEY_GOOGLE_CLIENT_SECRET", "SEPIA_KEY_MICROSOFT_CLIENT_SECRET", "SEPIA_KEY_SALESFORCE_CLIENT_SECRET"];
    for secret in ["SEPIA_STORE_PASSWORD", "SEPIA_SECRETS_KEY", "SEPIA_BACKUP_AGE_RECIPIENT", "SEPIA_KEY_SIGN_IN_SECRET"].into_iter().chain(apps) {
        assert!(example.lines().any(|l| l == format!("{secret}=")), "{secret} isn't there, empty, in .env.example");
    }
    assert!(example.contains("openssl rand -hex 32"));
    // What the example offers for signing in to Google, Microsoft and Salesforce reaches Sepia, here and in the trial.
    let trial: Value = serde_norway::from_str(&read("compose.yaml")).unwrap();
    for name in example.lines().filter_map(|l| l.split_once('=')).map(|(n, _)| n).filter(|n| ["_GOOGLE_", "_MICROSOFT_", "_SALESFORCE_"].iter().any(|s| n.contains(s))) {
        for given in [&compose, &trial] {
            assert_eq!(given["services"]["sepia"]["environment"][name], format!("${{{name}:-}}"), "{name}");
        }
    }
}

// --- The trial image -------------------------------------------------------------------------------------------------

#[test]
fn both_images_have_the_apps_and_only_the_trial_names_a_key_file() {
    let (trial, prod) = (read("deploy/Dockerfile"), read("deploy/prod/Dockerfile"));
    for (name, image) in [("deploy/Dockerfile", &trial), ("deploy/prod/Dockerfile", &prod)] {
        assert!(image.lines().any(|l| l == "COPY samples/apps samples/apps"), "{name} leaves out the app packs");
        assert!(image.contains("SEPIA_APPS=/sepia/samples/apps"), "{name} doesn't say where the app packs are");
    }
    // The file the trial's image names is the one deploy/start.sh keeps the key it makes in.
    assert!(trial.contains("SEPIA_SECRETS_KEY_FILE=/sepia/data/secrets-key"));
    let start = read("deploy/start.sh");
    assert!(start.contains("cd /sepia\n") && start.contains("> data/secrets-key.new") && start.contains("mv data/secrets-key.new data/secrets-key"));
    for file in ["deploy/prod/Dockerfile", "deploy/prod/docker-compose.yml", "deploy/prod/.env.example", "deploy/prod/run.sh"] {
        assert!(!read(file).contains("SEPIA_SECRETS_KEY_FILE"), "{file} takes the key from a file");
    }
}

/// Search by meaning, scans, approved calls and agents all work from the first start, with nothing to fetch or run.
#[test]
fn both_images_have_the_models_and_run_the_outbox_beside_the_engine() {
    for (name, starts) in [("deploy/Dockerfile", "deploy/start.sh"), ("deploy/prod/Dockerfile", "deploy/prod/run.sh")] {
        let image = read(name);
        for line in ["RUN python deploy/get_model.py", "COPY --from=models /src/data/models models", "COPY deploy/MODELS.md models/README.md"] {
            assert!(image.lines().any(|l| l == line), "{name} has no line `{line}`");
        }
        assert!(image.contains("SEPIA_SHIPPED_MODELS=/sepia/models"), "{name} doesn't say where its models are");
        assert!(image.contains("deploy/serve.sh") && image.contains("deploy/ready.py"), "{name} leaves out what starts the outbox");
        assert!(read(starts).contains("exec bash deploy/serve.sh"), "{starts} doesn't start the outbox");
    }
    let serve = read("deploy/serve.sh");
    assert!(serve.contains("--agents") && serve.contains("sepia-worker outbox data/model"));
    // Every model the images have is named with where it's from and its licence.
    let (fetched, said) = (read("deploy/get_model.py"), read("deploy/MODELS.md"));
    let usual = fetched.lines().find_map(|l| l.strip_prefix("USUAL = [")).unwrap().trim_end_matches(']');
    let models: Vec<&str> = usual.split(',').map(|m| m.trim().trim_matches('"')).collect();
    assert_eq!(models.len(), 3, "{models:?}");
    assert!(models.iter().all(|m| said.contains(&format!("| `{m}` |"))), "deploy/MODELS.md leaves out one of {models:?}");
    // A showcase runs each round itself, and only one outbox may run on a store.
    for sample in ["unseen", "adventureworks", "crm", "maritime"] {
        let stack: Value = serde_norway::from_str(&read(&format!("samples/{sample}/showcase/compose.yaml"))).unwrap();
        assert_eq!(stack["services"]["sepia"]["environment"]["SEPIA_BACKGROUND"], "off", "{sample}");
    }
}

// --- The release workflow ------------------------------------------------------------------------------------------

#[test]
fn the_release_workflow_pins_its_actions_and_scans_before_it_pushes() {
    let text = read(".github/workflows/release.yml");
    let flow: Value = serde_norway::from_str(&text).unwrap();
    // On a `v*` tag, and by hand with a version.
    assert_eq!(flow["on"]["push"]["tags"], serde_json::json!(["v*"]));
    assert_eq!(flow["on"]["workflow_dispatch"]["inputs"]["version"]["required"], true);
    // GITHUB_TOKEN may push packages and read the code, and nothing more.
    assert_eq!(flow["permissions"], serde_json::json!({ "contents": "read", "packages": "write" }));
    let steps = flow["jobs"]["image"]["steps"].as_array().unwrap();
    let join = flow["jobs"]["quickstart"]["steps"].as_array().unwrap();
    // Every action is pinned to a commit, never a branch or a tag, which can be moved.
    for step in steps.iter().chain(join) {
        if let Some(uses) = step["uses"].as_str() {
            let (_, commit) = uses.split_once('@').unwrap_or_else(|| panic!("{uses} isn't pinned"));
            assert!(commit.len() == 40 && commit.chars().all(|c| c.is_ascii_hexdigit()), "{uses} isn't pinned to a commit");
        }
    }
    let at = |what: &str| steps.iter().position(|s| s.to_string().contains(what)).unwrap_or_else(|| panic!("no step uses {what}"));
    // It builds deploy/prod's image and the quickstart's, for both kinds of processor, writes a CycloneDX SBOM of each,
    // scans each with Trivy, and only pushes after the scan that can stop it. The quickstart's halves are joined after that.
    let built: Vec<(&str, &str)> = flow["jobs"]["image"]["strategy"]["matrix"]["include"].as_array().unwrap().iter().map(|v| (v["file"].as_str().unwrap(), v["suffix"].as_str().unwrap())).collect();
    assert_eq!(built, [("deploy/prod/Dockerfile", ""), ("deploy/Dockerfile", "-quickstart-amd64"), ("deploy/Dockerfile", "-quickstart-arm64")]);
    assert_eq!(steps[at("docker/build-push-action")]["with"]["file"], "${{ matrix.file }}");
    assert_eq!(flow["jobs"]["quickstart"]["needs"], "image");
    assert!(steps[at("docker/build-push-action")]["with"]["push"] == false);
    // Microsoft's driver is only ever built in by whoever accepts its licence, so no released image has it.
    assert!(!text.contains("SQLSERVER_ODBC=") && read("deploy/prod/Dockerfile").contains("ARG SQLSERVER_ODBC="));
    // What `docker compose up` downloads is what the workflow pushes, and it can still be built from a checkout.
    let compose: Value = serde_norway::from_str(&read("compose.yaml")).unwrap();
    assert_eq!(compose["services"]["sepia"]["image"], "${SEPIA_IMAGE:-ghcr.io/lucas19919/sepia:latest-quickstart}");
    assert_eq!(compose["services"]["sepia"]["build"]["dockerfile"], "deploy/Dockerfile");
    assert!(text.contains("$IMAGE:latest-quickstart"));
    assert_eq!(steps[at("anchore/sbom-action")]["with"]["format"], "cyclonedx-json");
    let stops = steps.iter().position(|s| s["uses"].as_str().is_some_and(|u| u.starts_with("aquasecurity/trivy-action")) && s["with"]["exit-code"] == "1").expect("a Trivy scan stops the release");
    assert!(stops < at("docker push"), "the image is pushed before it's scanned");
    assert!(steps[at("docker/login-action")]["with"]["password"] == "${{ secrets.GITHUB_TOKEN }}");
    // Building it needs no other secret: everything Sepia is built from is in the repository, or public.
    assert_eq!(text.matches("secrets.").count(), text.matches("secrets.GITHUB_TOKEN").count());
}

// --- Backups -------------------------------------------------------------------------------------------------------

fn docker(args: &[&str]) -> String {
    let out = Command::new("docker").args(args).env("MSYS_NO_PATHCONV", "1").output().unwrap_or_else(|e| panic!("Docker isn't there ({e}). The backup test runs deploy/prod's scripts against the test store's container."));
    assert!(out.status.success(), "docker {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).to_string()
}

fn count(dsn: &str, sql: &str) -> i64 {
    Client::connect(dsn, NoTls).unwrap().query_one(sql, &[]).unwrap().get(0)
}

/// age and its key, real where age is installed, and otherwise `tests/fakes/age`'s stand-in.
fn age(dir: &Path) -> (String, PathBuf, bool) {
    let identity = dir.join("backup.key");
    let real = Command::new("sh").args(["-c", "command -v age && command -v age-keygen"]).output().is_ok_and(|o| o.status.success());
    if real {
        let made = Command::new("age-keygen").arg("-o").arg(&identity).output().unwrap();
        let said = String::from_utf8_lossy(&made.stderr).to_string();
        let recipient = said.lines().find_map(|l| l.strip_prefix("Public key: ")).unwrap_or_else(|| panic!("age-keygen said: {said}")).trim().to_string();
        (recipient, identity, true)
    } else {
        eprintln!("age isn't installed, so the backup test uses tests/fakes/age, which doesn't encrypt");
        let recipient = "age1fakerecipientforsepiastests".to_string();
        std::fs::write(&identity, &recipient).unwrap();
        (recipient, identity, false)
    }
}

#[test]
fn a_backup_restores_into_a_scratch_database_with_every_row_then_replaces_the_store_and_data() {
    let compiled = compiled();
    let (name, dsn) = store::seeded("production", &compiled.ontology, DATA);
    drop(Engine::open(&compiled, &dsn).unwrap());
    let container = std::env::var("SEPIA_TEST_STORE_CONTAINER").unwrap_or_else(|_| "sepia-core-test-store-1".to_string());
    let host = std::env::temp_dir().join(format!("sepia-backup-{name}"));
    // The scripts run in sh, which takes / in a path, as Git Bash does on Windows.
    let slashed = |path: &Path| path.to_string_lossy().replace('\\', "/");
    let _ = std::fs::remove_dir_all(&host);
    std::fs::create_dir_all(&host).unwrap();
    let (recipient, identity, real_age) = age(&host);

    // What /sepia/data would hold, in a folder of the test store's container, with the model and a file Sepia keeps.
    let data = format!("/tmp/{name}/data");
    docker(&["exec", &container, "sh", "-c", &format!("rm -rf /tmp/{name} && mkdir -p {data}/model {data}/blobs && echo 'language: \"0.1\"' > {data}/model/ontology.yaml && printf 'kept' > {data}/blobs/a.bin && echo first > {data}/notes.txt")]);

    let fakes = repo().join("tests/fakes/age");
    let path = std::env::var("PATH").unwrap_or_default();
    let separator = if cfg!(windows) { ";" } else { ":" };
    let script = |args: &[&str]| {
        let mut command = Command::new("sh");
        command.args(args).current_dir(repo());
        command
            .env("SEPIA_STORE_CONTAINER", &container)
            .env("SEPIA_DATA_CONTAINER", &container)
            .env("SEPIA_STORE_DATABASE", &name)
            .env("SEPIA_DATA_DIR", &data)
            .env("SEPIA_BACKUP_DIR", slashed(&host.join("backups")))
            .env("SEPIA_BACKUP_AGE_RECIPIENT", &recipient)
            .env("SEPIA_BACKUP_AGE_IDENTITY", slashed(&identity))
            .env("MSYS_NO_PATHCONV", "1")
            .env_remove("RESTIC_REPOSITORY")
            .env_remove("BORG_REPO");
        if !real_age {
            command.env("PATH", format!("{}{separator}{path}", fakes.display()));
        }
        let out = command.output().unwrap();
        (out.status.success(), format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
    };
    let archives = || {
        let mut found: Vec<PathBuf> = std::fs::read_dir(host.join("backups")).map(|d| d.map(|e| e.unwrap().path()).filter(|p| p.extension().is_some_and(|e| e == "age")).collect()).unwrap_or_default();
        found.sort();
        found
    };

    // Without a recipient, there's no backup, and it says how to make one.
    let (ok, said) = {
        let mut command = Command::new("sh");
        command.arg("deploy/prod/backup.sh").current_dir(repo()).env("SEPIA_STORE_CONTAINER", &container).env("SEPIA_BACKUP_AGE_RECIPIENT", "").env("SEPIA_BACKUP_DIR", slashed(&host.join("backups")));
        let out = command.output().unwrap();
        (out.status.success(), String::from_utf8_lossy(&out.stderr).to_string())
    };
    assert!(!ok && said.contains("age-keygen"), "{said}");
    assert!(archives().is_empty());

    let (ok, said) = script(&["deploy/prod/backup.sh"]);
    assert!(ok, "the backup failed: {said}");
    let made = archives();
    assert_eq!(made.len(), 1, "{said}");
    let archive = slashed(&made[0]);
    assert!(said.contains("3 rows") || said.contains(" rows"), "{said}");
    // Nothing unencrypted is left beside it.
    let left: Vec<String> = std::fs::read_dir(host.join("backups")).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().to_string()).collect();
    assert_eq!(left.len(), 1, "{left:?}");
    if real_age {
        let bytes = std::fs::read(&made[0]).unwrap();
        assert!(!String::from_utf8_lossy(&bytes).contains("INV-SECRET"), "the backup isn't encrypted");
    }

    // Things change after the backup: an invoice goes, one is added, and the data folder changes.
    let mut client = Client::connect(&dsn, NoTls).unwrap();
    client.batch_execute(r#"DELETE FROM objects."Invoice" WHERE _id = 'I1'; INSERT INTO objects."Invoice" (_id, _level, _first_sync, _last_change, number) VALUES ('I9', 1, 2, 2, 'INV-LATER');"#).unwrap();
    drop(client);
    docker(&["exec", &container, "sh", "-c", &format!("echo changed > {data}/notes.txt && echo new > {data}/model/later.yaml && mv {data}/blobs/a.bin {data}/blobs/moved.bin")]);

    // A damaged backup is refused before anything is touched.
    let damaged = host.join("damaged.tar.age");
    let mut bytes = std::fs::read(&made[0]).unwrap();
    let middle = bytes.len() / 2;
    bytes[middle] ^= 0xff;
    std::fs::write(&damaged, bytes).unwrap();
    let (ok, said) = script(&["deploy/prod/restore.sh", "--check", &slashed(&damaged)]);
    assert!(!ok, "a damaged backup was taken: {said}");
    assert_eq!(count(&dsn, r#"SELECT count(*) FROM objects."Invoice" WHERE _id = 'I9'"#), 1);

    // --check restores into a scratch database, checks every table's rows, and changes nothing.
    let (ok, said) = script(&["deploy/prod/restore.sh", "--check", &archive]);
    assert!(ok, "the check failed: {said}");
    assert!(said.contains("rows match") && said.contains("nothing was changed"), "{said}");
    assert_eq!(count(&dsn, r#"SELECT count(*) FROM objects."Invoice" WHERE _id = 'I9'"#), 1, "--check changed the store");
    let scratch = format!("{name}_restoring");
    let admin = store::dsn("postgres");
    assert_eq!(count(&admin, &format!("SELECT count(*) FROM pg_database WHERE datname = '{scratch}'")), 0, "the scratch database was left");

    // A restore puts back the store and the data as they were backed up, keeping the store as it was beside them.
    let (ok, said) = script(&["deploy/prod/restore.sh", &archive]);
    assert!(ok, "the restore failed: {said}");
    assert_eq!(count(&dsn, r#"SELECT count(*) FROM objects."Invoice""#), 3);
    assert_eq!(count(&dsn, r#"SELECT count(*) FROM objects."Invoice" WHERE _id = 'I1'"#), 1);
    assert_eq!(count(&dsn, r#"SELECT count(*) FROM objects."Invoice" WHERE _id = 'I9'"#), 0);
    // The system tables came back too.
    assert!(count(&dsn, "SELECT count(*) FROM information_schema.tables WHERE table_schema = 'sepia'") > 10);
    let before: String = Client::connect(&admin, NoTls).unwrap().query_one(&format!("SELECT datname::text FROM pg_database WHERE datname LIKE '{name}\\_before\\_%'"), &[]).unwrap().get(0);
    let before_dsn = store::dsn(&before);
    assert_eq!(count(&before_dsn, r#"SELECT count(*) FROM objects."Invoice" WHERE _id = 'I9'"#), 1, "the store as it was isn't kept");
    let files = docker(&["exec", &container, "sh", "-c", &format!("cd {data} && find . -type f | sort && cat notes.txt blobs/a.bin")]);
    assert_eq!(files.trim(), "./blobs/a.bin\n./model/ontology.yaml\n./notes.txt\nfirst\nkept", "{files}");
    // It backed up how things were first.
    assert_eq!(archives().len(), 2, "{said}");

    store::drop(&before);
    store::drop(&name);
    docker(&["exec", &container, "rm", "-rf", &format!("/tmp/{name}")]);
    let _ = std::fs::remove_dir_all(&host);
}
