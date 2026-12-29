//! The test store, shared by every crate's tests: where each test gets a database of its own, and the templates
//! those databases are copied from.
//!
//! Every database a test makes is on the test store, `SEPIA_TEST_STORE` (127.0.0.1:55442 unless it's set), never on
//! the store with the dev data. A suite's schema and seed are built once into a template, named after the suite and a
//! hash of what went into it, and each test gets a copy, which takes a fraction of the time. Templates are kept between
//! runs, so a run only builds the ones whose suite, model, seed or schema changed.
//!
//! Names start with a short hash of the crate's folder, so they belong to one checkout: `sepia_t_<checkout>_…` for a
//! test's database, and `sepia_tpl_<checkout>_…` for a template. A test drops its own database when it ends, and the
//! first test of a run drops whatever that checkout's killed runs left, and its templates from older suites, so nothing
//! piles up. A run holds a lock for its checkout while it runs, so a second run in the same checkout waits for it
//! rather than dropping its databases.
#![allow(dead_code)]

use postgres::{Client, NoTls};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

/// Where the test store is, as host:port.
pub fn address() -> (String, String) {
    let address = std::env::var("SEPIA_TEST_STORE").unwrap_or_else(|_| "127.0.0.1:55442".to_string());
    match address.rsplit_once(':') {
        Some((host, port)) => (host.to_string(), port.to_string()),
        None => (address, "55442".to_string()),
    }
}

/// How to reach a database on the test store.
pub fn dsn(database: &str) -> String {
    let (host, port) = address();
    format!("host={host} port={port} user=sepia password=sepia-dev dbname={database}")
}

fn hash(text: &str) -> String {
    Sha256::digest(text.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

/// This checkout's part of every name.
fn checkout() -> &'static str {
    static ID: OnceLock<String> = OnceLock::new();
    ID.get_or_init(|| hash(env!("CARGO_MANIFEST_DIR"))[..6].to_string())
}

/// What the store's tables are made by, so a template made by an older schema is never copied.
fn schema() -> String {
    let mut text = include_str!("../../crates/schema/src/lib.rs").to_string();
    for migration in sepia_schema::MIGRATIONS {
        text.push_str(migration.sql);
    }
    text
}

/// A suite's part of a template's name: the suite and a hash of its file and the schema. A template of a suite that
/// has changed since is stale, and dropped at the start of the next run.
fn generation(suite: &str) -> String {
    let source = crate::SUITES.iter().find(|(name, _)| *name == suite).map(|(_, source)| *source).unwrap_or_else(|| {
        panic!("There's no suite called {suite} in tests/all.rs. Name the suite after its file, the way all.rs lists it.")
    });
    format!("sepia_tpl_{}_{suite}_{}", checkout(), &hash(&format!("{}{source}", schema()))[..6])
}

pub fn admin() -> Client {
    start();
    connect_admin()
}

fn connect_admin() -> Client {
    Client::connect(&dsn("postgres"), NoTls).unwrap_or_else(|e| {
        panic!("The test store isn't running ({e}). Start it with `docker compose -p sepia-core up -d test-store` in deploy/.")
    })
}

/// Runs a statement that needs a database nobody is connected to, waiting a little for connections that are closing.
fn without_others(admin: &mut Client, sql: &str) {
    for attempt in 0.. {
        match admin.batch_execute(sql) {
            Ok(()) => return,
            // 55006 is "object in use": a connection that was just closed may take a moment to leave.
            Err(e) if attempt < 100 && e.code().is_some_and(|c| c.code() == "55006") => std::thread::sleep(Duration::from_millis(100)),
            Err(e) => panic!("The test store refused `{sql}`: {e}. If it keeps refusing, recreate the test store as deploy/docker-compose.yml says."),
        }
    }
}

/// Once a run: takes this checkout's lock, and drops what earlier runs left.
fn start() {
    static STARTED: OnceLock<Mutex<Client>> = OnceLock::new();
    STARTED.get_or_init(|| {
        let mut lock = connect_admin();
        let key = i32::from_str_radix(&checkout()[..6], 16).unwrap();
        // The lock is held by this connection, which is never closed, so it lasts until the run's process ends,
        // however it ends.
        let free: bool = lock.query_one("SELECT pg_try_advisory_lock(7364923, $1)", &[&key]).unwrap().get(0);
        if !free {
            eprintln!("Another test run in this checkout is using the test store. This one waits for it to finish.");
            lock.batch_execute(&format!("SELECT pg_advisory_lock(7364923, {key})")).unwrap();
        }
        sweep(&mut connect_admin());
        Mutex::new(lock)
    });
}

/// Drops this checkout's databases that killed runs left on a server, and its templates from older suites.
fn sweep(admin: &mut Client) {
    let current: Vec<String> = crate::SUITES.iter().map(|(suite, _)| format!("{}_", generation(suite))).collect();
    let names: Vec<String> = admin.query("SELECT datname FROM pg_database", &[]).unwrap().iter().map(|r| r.get(0)).collect();
    for name in names {
        let leftover = name.starts_with(&format!("sepia_t_{}_", checkout()));
        let stale = name.starts_with(&format!("sepia_tpl_{}_", checkout())) && (name.ends_with("_new") || !current.iter().any(|c| name.starts_with(c)));
        if leftover || stale {
            without_others(admin, &format!("DROP DATABASE IF EXISTS {name} WITH (FORCE)"));
        }
    }
}

/// How to reach a database on the server whose admin database `admin_dsn` reaches, as `dbname=postgres`.
fn on(admin_dsn: &str, database: &str) -> String {
    assert!(admin_dsn.contains("dbname=postgres"), "A server's admin login reaches its `postgres` database: {admin_dsn}");
    admin_dsn.replace("dbname=postgres", &format!("dbname={database}"))
}

/// A name of this checkout's for a throwaway database, on the test store or anywhere else.
pub fn name(suite: &str) -> String {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    start();
    format!("sepia_t_{}_{suite}_{}", checkout(), NEXT.fetch_add(1, Ordering::SeqCst))
}

/// Drops what this checkout's killed runs left on another server, such as the sample ERP, and its templates there
/// from older suites, once a run.
pub fn clean(admin_dsn: &str) {
    static CLEANED: Mutex<Vec<String>> = Mutex::new(Vec::new());
    let mut cleaned = CLEANED.lock().unwrap_or_else(|e| e.into_inner());
    if cleaned.iter().any(|d| d == admin_dsn) {
        return;
    }
    start();
    sweep(&mut connect_to(admin_dsn));
    cleaned.push(admin_dsn.to_string());
}

/// An empty database of the test's own, as its name and how to reach it.
pub fn empty(suite: &str) -> (String, String) {
    let name = name(suite);
    admin().batch_execute(&format!("CREATE DATABASE {name}")).unwrap();
    let dsn = dsn(&name);
    (name, dsn)
}

/// A template of the suite's, built by `build` from the dsn it's given, unless one built from the same `key` is
/// there already. `key` is everything the build depends on that the suite's file and the schema don't say, such as
/// a model or seed it's given.
pub fn template(suite: &str, key: &str, build: impl FnOnce(&str)) -> String {
    template_at(&dsn("postgres"), suite, key, None, build)
}

fn connect_to(admin_dsn: &str) -> Client {
    Client::connect(admin_dsn, NoTls).unwrap_or_else(|e| panic!("A server the tests use isn't running ({e}). Start the containers in deploy/."))
}

/// The same on another server, such as the sample ERP, whose admin database `admin_dsn` reaches. The template starts
/// as a copy of `from` when it's given, and empty otherwise. Templates there are dropped when stale the same way, by
/// `clean`.
pub fn template_at(admin_dsn: &str, suite: &str, key: &str, from: Option<&str>, build: impl FnOnce(&str)) -> String {
    // Each template has a lock of its own, which says whether it's there, so two tests never build the same one and
    // nobody waits for another. Another run in this checkout waits for this one, so it never builds one at the same time
    // either.
    static BUILT: Mutex<BTreeMap<String, Arc<Mutex<bool>>>> = Mutex::new(BTreeMap::new());
    start();
    let template = format!("{}_{}", generation(suite), &hash(key)[..8]);
    let own = BUILT.lock().unwrap_or_else(|e| e.into_inner()).entry(format!("{admin_dsn} {template}")).or_default().clone();
    let mut built = own.lock().unwrap_or_else(|e| e.into_inner());
    if *built {
        return template;
    }
    let mut admin = connect_to(admin_dsn);
    let there = admin.query_opt("SELECT 1 FROM pg_database WHERE datname = $1", &[&template]).unwrap().is_some();
    if !there {
        // Built under another name and renamed when it's done, so a run killed while building leaves no template
        // half made.
        let building = format!("{template}_new");
        without_others(&mut admin, &format!("DROP DATABASE IF EXISTS {building} WITH (FORCE)"));
        match from {
            Some(from) => without_others(&mut admin, &format!("CREATE DATABASE {building} TEMPLATE {from}")),
            None => admin.batch_execute(&format!("CREATE DATABASE {building}")).unwrap(),
        }
        build(&on(admin_dsn, &building));
        without_others(&mut admin, &format!("ALTER DATABASE {building} RENAME TO {template}"));
        // Nothing connects to a template, not even autovacuum, so copying it never waits.
        admin.batch_execute(&format!("ALTER DATABASE {template} ALLOW_CONNECTIONS false")).unwrap();
    }
    *built = true;
    template
}

/// A database of the test's own, copied from a template, as its name and how to reach it.
pub fn copy(suite: &str, template: &str) -> (String, String) {
    copy_at(&dsn("postgres"), suite, template)
}

/// The same on another server. The test drops it with `drop_at`.
pub fn copy_at(admin_dsn: &str, suite: &str, template: &str) -> (String, String) {
    let name = name(suite);
    without_others(&mut connect_to(admin_dsn), &format!("CREATE DATABASE {name} TEMPLATE {template}"));
    let dsn = on(admin_dsn, &name);
    (name, dsn)
}

/// A database of the test's own, with every table the ontology has and `data` written into it. It's copied from a
/// template the first time a suite asks for the same ontology and data.
pub fn seeded(suite: &str, ontology: &sepia_ontology::model::Ontology, data: &str) -> (String, String) {
    let key = format!("{ontology:?}\n{data}");
    let template = template(suite, &key, |dsn| {
        let mut client = Client::connect(dsn, NoTls).unwrap();
        let mut txn = client.transaction().unwrap();
        sepia_schema::ensure_schema(&mut txn, ontology).unwrap();
        txn.batch_execute(data).unwrap();
        txn.commit().unwrap();
    });
    copy(suite, &template)
}

/// Drops a test's database. Every test calls it when it ends, from its fixture's `Drop`.
pub fn drop(name: &str) {
    drop_at(&dsn("postgres"), name);
}

/// The same on another server.
pub fn drop_at(admin_dsn: &str, name: &str) {
    if let Ok(mut admin) = Client::connect(admin_dsn, NoTls) {
        let _ = admin.batch_execute(&format!("DROP DATABASE IF EXISTS {name} WITH (FORCE)"));
    }
}
