//! One customer in two systems becomes one record, and unsure matches go to quarantine. This runs the real
//! connectors and the worker against local servers shaped like Stripe's and Salesforce's APIs, following
//! the story in samples/crm/seed.py. Needs the store from `docker compose up` in `deploy/`.

use crate::store;
use postgres::{Client, NoTls};
use serde_json::Value;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

pub(crate) fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn python() -> Vec<String> {
    std::env::var("SEPIA_PYTHON").unwrap_or_else(|_| "python".to_string()).split_whitespace().map(str::to_string).collect()
}

/// The crm sample's two systems, as local servers, and a store of its own. The `joined` suite uses it too.
pub(crate) struct World {
    apis: Child,
    pub(crate) billing: String,
    pub(crate) crm: String,
    pub(crate) raw: PathBuf,
    pub(crate) store: String,
    name: String,
}

impl World {
    pub(crate) fn new(label: &str) -> Self {
        let python = python();
        let (program, prefix) = python.split_first().unwrap();
        let mut apis = Command::new(program)
            .args(prefix)
            .arg(repo().join("tests/fakes/apis.py"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("python runs");
        let mut line = String::new();
        BufReader::new(apis.stdout.take().unwrap()).read_line(&mut line).unwrap();
        let ports: Value = serde_json::from_str(&line).unwrap_or_else(|_| panic!("the servers didn't start: {line}"));
        let (name, store) = store::empty(&format!("merge_{label}"));
        Self {
            apis,
            billing: format!("http://127.0.0.1:{}?key=sk_test_fake", ports["stripe"]),
            crm: format!("http://127.0.0.1:{}?client_id=fake-client&client_secret=fake-secret", ports["salesforce"]),
            raw: std::env::temp_dir().join(format!("{name}-raw")),
            store,
            name,
        }
    }

    pub(crate) fn seed(&self, step: &str) {
        let python = python();
        let (program, prefix) = python.split_first().unwrap();
        let output = Command::new(program)
            .args(prefix)
            .arg(repo().join("samples/crm/seed.py"))
            .arg(step)
            .env("SEPIA_SOURCE_BILLING_DSN", &self.billing)
            .env("SEPIA_SOURCE_CRM_DSN", &self.crm)
            .env("SEPIA_ALLOW_LOCAL_SERVICES", "1")
            .output()
            .unwrap();
        assert!(output.status.success(), "seed {step}: {} {}", String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
    }

    pub(crate) fn sync_model(&self, model: &Path) -> Value {
        let python = std::env::var("SEPIA_PYTHON").unwrap_or_else(|_| "python".to_string());
        let output = Command::new(env!("CARGO_BIN_EXE_sepia-worker"))
            .current_dir(repo())
            .arg("sync")
            .arg(model)
            .args(["--store", &self.store, "--python", &python])
            .arg("--raw")
            .arg(&self.raw)
            .env("SEPIA_SOURCE_BILLING_DSN", &self.billing)
            .env("SEPIA_SOURCE_CRM_DSN", &self.crm)
            .env("SEPIA_ALLOW_LOCAL_SERVICES", "1")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        serde_json::from_str(stdout.lines().last().unwrap_or_default()).unwrap_or_else(|_| panic!("no verdict: {stdout} {}", String::from_utf8_lossy(&output.stderr)))
    }

    pub(crate) fn sync(&self) -> Value {
        let verdict = self.sync_model(&repo().join("samples/crm"));
        assert_eq!(verdict["ok"], true, "{verdict}");
        verdict["sync"].clone()
    }

    pub(crate) fn store(&self) -> Client {
        Client::connect(&self.store, NoTls).unwrap()
    }
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = self.apis.kill();
        let _ = self.apis.wait();
        let _ = std::fs::remove_dir_all(&self.raw);
        store::drop(&self.name);
    }
}

/// What a changed copy of the sample's model still needs beside its ontology: its bindings and both systems' profiles.
fn copy_the_rest_of_the_model(dir: &Path) {
    let sample = repo().join("samples/crm");
    std::fs::copy(sample.join("bindings.yaml"), dir.join("bindings.yaml")).unwrap();
    std::fs::create_dir_all(dir.join("connectors")).unwrap();
    std::fs::copy(sample.join("connectors/billing.yaml"), dir.join("connectors/billing.yaml")).unwrap();
    std::fs::copy(sample.join("connectors/crm.yaml"), dir.join("connectors/crm.yaml")).unwrap();
}

fn count(client: &mut Client, sql: &str) -> i64 {
    client.query_one(sql, &[]).unwrap().get(0)
}

/// A customer's id, name and whether it's quarantined or missing, found by a source record it holds.
fn text_of(client: &mut Client, sql: &str) -> Option<String> {
    client.query_opt(sql, &[]).unwrap().and_then(|r| r.get(0))
}

fn customer_by_email(client: &mut Client, email: &str) -> String {
    text_of(client, &format!("SELECT _id FROM objects.\"Customer\" WHERE email = '{email}'")).unwrap_or_else(|| panic!("no customer with {email}"))
}

#[test]
fn one_customer_in_two_systems_becomes_one_record() {
    let world = World::new("story");
    world.seed("first");

    // The first sync.
    let first = world.sync();
    let mut store = world.store();
    assert_eq!(first["source_rows"].as_i64().unwrap(), 7 + 9 + 5 + 4 + 2, "accounts, customers, contacts, invoices and opportunities: {first}");
    // Eight firms went in, in sixteen rows. Cog's two rows and Hale's three are unsure, so six records come out.
    assert_eq!(count(&mut store, "SELECT count(*) FROM objects.\"Customer\""), 6, "{first}");
    assert_eq!(first["types"]["Customer"]["merged"], 4, "Acme, Bolt, Fern and Gale: {first}");
    assert_eq!(first["types"]["Customer"]["quarantined"], 5, "{first}");

    // Acme: sales wins what both hold, and each value says where it came from.
    let acme = customer_by_email(&mut store, "ana@acme.example");
    let row = store
        .query_one(
            "SELECT name, phone, country, account_number, annual_revenue__amount::float8, annual_revenue__currency, balance__amount::float8, balance__currency, _sources::text
             FROM objects.\"Customer\" WHERE _id = $1",
            &[&acme],
        )
        .unwrap();
    assert_eq!(row.get::<_, String>(0), "Acme Corp");
    assert_eq!(row.get::<_, String>(1), "+1 555 0100");
    assert_eq!(row.get::<_, String>(2), "United States");
    assert_eq!(row.get::<_, String>(3), "SEPIA-001");
    assert_eq!(row.get::<_, f64>(4), 1_000_000.0);
    assert_eq!(row.get::<_, String>(5), "USD");
    assert_eq!(row.get::<_, f64>(6), 1250.0, "only billing holds the balance, in cents");
    assert_eq!(row.get::<_, String>(7), "USD", "and it's in capitals, whatever the source said");
    let sources: Value = serde_json::from_str(&row.get::<_, String>(8)).unwrap();
    assert!(sources["name"].as_str().unwrap().starts_with("crm:"), "{sources}");
    assert!(sources["balance"].as_str().unwrap().starts_with("billing:"), "{sources}");
    assert!(acme.starts_with("crm:"), "a new record takes its best row's id: {acme}");
    assert_eq!(count(&mut store, &format!("SELECT count(*) FROM sepia.identity WHERE object_type = 'Customer' AND object_id = '{acme}'")), 2);
    // Each system's own value is kept beside the one that won, so the record can show both.
    let offered: Value = serde_json::from_str(&text_of(&mut store, &format!("SELECT _offered::text FROM objects.\"Customer\" WHERE _id = '{acme}'")).unwrap()).unwrap();
    let names = offered["name"].as_object().unwrap_or_else(|| panic!("no names: {offered}"));
    assert_eq!(names.len(), 2, "{offered}");
    assert!(names.keys().any(|k| k.starts_with("crm:")) && names.keys().any(|k| k.starts_with("billing:")), "{offered}");
    assert_eq!(names[sources["name"].as_str().unwrap()], "Acme Corp", "the one that won is among them: {offered}");
    assert!(offered["balance"].is_null(), "only billing holds the balance, so there's nothing to compare: {offered}");
    // A record from one system has nothing to compare.
    assert_eq!(count(&mut store, "SELECT count(*) FROM objects.\"Customer\" WHERE email = 'dan@dune.example' AND _offered IS NOT NULL"), 0);

    // History says which source each first value came from.
    assert_eq!(text_of(&mut store, &format!("SELECT source FROM sepia.history WHERE object_id = '{acme}' AND property = 'balance'")).unwrap(), "billing");
    assert_eq!(text_of(&mut store, &format!("SELECT source FROM sepia.history WHERE object_id = '{acme}' AND property = 'name'")).unwrap(), "crm");

    // Bolt matched on email alone, and billing fills what sales doesn't hold, in its own currency.
    let bolt = customer_by_email(&mut store, "ben@bolt.example");
    let row = store.query_one("SELECT name, phone, balance__amount::float8, balance__currency FROM objects.\"Customer\" WHERE _id = $1", &[&bolt]).unwrap();
    assert_eq!(row.get::<_, String>(0), "Bolt Ltd");
    assert_eq!(row.get::<_, String>(1), "+44 20 0000 0000");
    assert_eq!(row.get::<_, f64>(2), 300.0);
    assert_eq!(row.get::<_, String>(3), "EUR");

    // A timestamp from Stripe becomes a date, and an invoice's currency is its own.
    let row = store.query_one("SELECT due_on::text, total__amount::float8, total__currency FROM objects.\"Invoice\" WHERE number = 'INV-ACME-1'", &[]).unwrap();
    assert_eq!(row.get::<_, String>(0), "2027-01-01");
    assert_eq!(row.get::<_, f64>(1), 1250.0);
    assert_eq!(row.get::<_, String>(2), "USD");
    assert_eq!(text_of(&mut store, "SELECT total__currency FROM objects.\"Invoice\" WHERE number = 'INV-BOLT-1'").unwrap(), "EUR");

    // Links from both systems reach the one record.
    assert_eq!(count(&mut store, &format!("SELECT count(*) FROM sepia.links WHERE from_type = 'Invoice' AND link = 'customer' AND to_id = '{acme}'")), 1);
    assert_eq!(count(&mut store, &format!("SELECT count(*) FROM sepia.links WHERE from_type = 'Opportunity' AND link = 'customer' AND to_id = '{acme}'")), 1);

    // Cog's two rows agree on the account number but not the email, so neither is a record yet.
    assert_eq!(count(&mut store, "SELECT count(*) FROM objects.\"Customer\" WHERE name = 'Cog Works'"), 0);
    let reasons: Vec<String> = store
        .query("SELECT reasons::text FROM sepia.quarantine WHERE object_type = 'Customer' AND resolved_sync IS NULL", &[])
        .unwrap()
        .iter()
        .map(|r| r.get(0))
        .collect();
    assert_eq!(reasons.len(), 5);
    for reason in &reasons {
        assert!(reason.contains("different values") && reason.contains("crm:") && reason.contains("billing:"), "it names the rows: {reason}");
    }
    assert_eq!(reasons.iter().filter(|r| r.contains("[email]")).count(), 2, "Cog's rows disagree on email");
    assert_eq!(reasons.iter().filter(|r| r.contains("[account_number]")).count(), 3, "Hale's disagree on the number");

    // A chain of matches is one record, and it's fine for it to hold two rows from one source.
    let gale = customer_by_email(&mut store, "gus@gale.example");
    assert_eq!(count(&mut store, &format!("SELECT count(*) FROM sepia.identity WHERE object_id = '{gale}'")), 3);
    assert_eq!(text_of(&mut store, &format!("SELECT name FROM objects.\"Customer\" WHERE _id = '{gale}'")).unwrap(), "Gale Partners");
    // A chain that disagrees makes nothing.
    assert_eq!(count(&mut store, "SELECT count(*) FROM objects.\"Customer\" WHERE name LIKE 'Hale%'"), 0);
    // Its invoice has no customer to point at, so it waits too.
    assert_eq!(count(&mut store, "SELECT count(*) FROM sepia.quarantine WHERE object_type = 'Invoice' AND resolved_sync IS NULL"), 1);

    // Firms in one system are records as they are.
    assert_eq!(text_of(&mut store, "SELECT name FROM objects.\"Customer\" WHERE email = 'dan@dune.example'").unwrap(), "Dune Inc");
    assert_eq!(text_of(&mut store, "SELECT name FROM objects.\"Customer\" WHERE email = 'eve@evergreen.example'").unwrap(), "Evergreen");

    // A sync with nothing new records nothing.
    let same = world.sync();
    assert_eq!(same["history_rows"], 0, "{same}");
    assert_eq!(same["links_added"], 0);
    assert_eq!(same["links_removed"], 0);
    assert_eq!(same["levels_changed"], 0);
    assert_eq!(same["types"]["Customer"]["unchanged"], 6, "{same}");
    assert_eq!(same["records_folded"], 0);
    assert_eq!(customer_by_email(&mut store, "ana@acme.example"), acme, "a record keeps its id");

    // Sepia's own values must survive what comes next.
    let dune = customer_by_email(&mut store, "dan@dune.example");
    let evergreen = customer_by_email(&mut store, "eve@evergreen.example");
    let fern = customer_by_email(&mut store, "fay@fern.example");
    let fern_phone = text_of(&mut store, &format!("SELECT phone FROM objects.\"Customer\" WHERE _id = '{fern}'")).unwrap();
    assert_eq!(fern_phone, "+1 555 0606");

    // What changes between syncs.
    world.seed("second");
    let second = world.sync();

    // Cog's email was fixed, so it comes out of quarantine as one record, and its invoice follows.
    assert_eq!(count(&mut store, "SELECT count(*) FROM objects.\"Customer\" WHERE name = 'Cog Works'"), 1, "{second}");
    let cog = customer_by_email(&mut store, "cara@cog.example");
    assert_eq!(count(&mut store, &format!("SELECT count(*) FROM sepia.identity WHERE object_id = '{cog}'")), 2);
    assert_eq!(count(&mut store, &format!("SELECT count(*) FROM sepia.links WHERE from_type = 'Invoice' AND to_id = '{cog}'")), 1);
    assert_eq!(count(&mut store, "SELECT count(*) FROM sepia.quarantine WHERE object_type = 'Invoice' AND resolved_sync IS NULL AND source_row ->> 'number' = 'INV-COG-1'"), 0);

    // Dune turned out to be Evergreen, so two records become one, keeping the older ID. They first
    // appeared together, so the lower ID stays.
    assert_eq!(second["records_folded"], 1, "{second}");
    let survivor = customer_by_email(&mut store, "eve@evergreen.example");
    let (older, gone) = if dune < evergreen { (&dune, &evergreen) } else { (&evergreen, &dune) };
    assert_eq!(&survivor, older);
    assert_eq!(count(&mut store, &format!("SELECT count(*) FROM objects.\"Customer\" WHERE _id = '{gone}'")), 0);
    assert_eq!(text_of(&mut store, &format!("SELECT into_id FROM sepia.merges WHERE object_type = 'Customer' AND from_id = '{gone}'")).unwrap(), survivor);
    // Everything that pointed at either now points at the one, from both systems.
    assert_eq!(count(&mut store, &format!("SELECT count(*) FROM sepia.links WHERE from_type = 'Invoice' AND to_id = '{survivor}'")), 1);
    assert_eq!(count(&mut store, &format!("SELECT count(*) FROM sepia.links WHERE from_type = 'Opportunity' AND to_id = '{survivor}'")), 1);
    assert_eq!(count(&mut store, &format!("SELECT count(*) FROM sepia.links WHERE to_id = '{gone}' OR from_id = '{gone}'")), 0);
    assert_eq!(count(&mut store, &format!("SELECT count(*) FROM sepia.history WHERE object_id = '{survivor}' AND property = 'merged_from'")), 1);

    // Bolt's rows were one record, and now disagree. It keeps its last good values until someone decides.
    let row = store.query_one("SELECT email, _quarantined, name FROM objects.\"Customer\" WHERE _id = $1", &[&bolt]).unwrap();
    assert_eq!(row.get::<_, String>(0), "ben@bolt.example", "{second}");
    assert!(row.get::<_, bool>(1));
    assert_eq!(row.get::<_, String>(2), "Bolt Ltd");
    assert_eq!(count(&mut store, "SELECT count(*) FROM sepia.quarantine WHERE object_type = 'Customer' AND resolved_sync IS NULL"), 2 + 3, "Bolt's and Hale's: {second}");
    // Its invoice waits with it, and keeps its last good values and its link.
    assert_eq!(text_of(&mut store, "SELECT source_row ->> 'number' FROM sepia.quarantine WHERE object_type = 'Invoice' AND resolved_sync IS NULL").unwrap(), "INV-BOLT-1");
    assert_eq!(count(&mut store, &format!("SELECT count(*) FROM sepia.links WHERE from_type = 'Invoice' AND to_id = '{bolt}'")), 1);

    // Fern lost its sales row: it isn't missing, and it keeps what only sales gave it.
    let row = store.query_one("SELECT _source_missing, phone, industry, _sources::text FROM objects.\"Customer\" WHERE _id = $1", &[&fern]).unwrap();
    assert!(!row.get::<_, bool>(0), "billing still holds it");
    assert_eq!(row.get::<_, String>(1), "+1 555 0606");
    assert_eq!(row.get::<_, String>(2), "Retail");
    let sources: Value = serde_json::from_str(&row.get::<_, String>(3)).unwrap();
    assert!(sources["industry"].as_str().unwrap().starts_with("crm:"), "the value still says where it came from: {sources}");
    assert!(sources["name"].as_str().unwrap().starts_with("billing:"), "and a value billing can fill now comes from there: {sources}");
    assert_eq!(text_of(&mut store, &format!("SELECT name FROM objects.\"Customer\" WHERE _id = '{fern}'")).unwrap(), "Fern");

    // Syncing again changes nothing.
    let again = world.sync();
    assert_eq!(again["history_rows"], 0, "{again}");
    assert_eq!(again["records_folded"], 0);

    // Fern goes from billing too, so it has no rows left.
    world.seed("third");
    let third = world.sync();
    assert_eq!(third["types"]["Customer"]["missing"], 1, "{third}");
    assert!(store.query_one("SELECT _source_missing FROM objects.\"Customer\" WHERE _id = $1", &[&fern]).unwrap().get::<_, bool>(0));
}

#[test]
fn a_login_never_appears_in_an_error() {
    let world = World::new("login");
    world.seed("first");
    let secret = "sk_test_this_is_secret";
    let python = std::env::var("SEPIA_PYTHON").unwrap_or_else(|_| "python".to_string());
    let run = |billing: &str, crm: &str| -> String {
        let output = Command::new(env!("CARGO_BIN_EXE_sepia-worker"))
            .current_dir(repo())
            .arg("sync")
            .arg(repo().join("samples/crm"))
            .args(["--store", &world.store, "--python", &python])
            .arg("--raw")
            .arg(&world.raw)
            .env("SEPIA_SOURCE_BILLING_DSN", billing)
            .env("SEPIA_SOURCE_CRM_DSN", crm)
            .env("SEPIA_ALLOW_LOCAL_SERVICES", "1")
            .output()
            .unwrap();
        format!("{}{}", String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr))
    };
    // A key the service refuses.
    let wrong = world.billing.replace("sk_test_fake", secret);
    let said = run(&wrong, &world.crm);
    assert!(said.contains("source_unreachable") && said.contains("Invalid API Key"), "{said}");
    assert!(!said.contains(secret), "{said}");
    // Salesforce credentials the service refuses.
    let wrong = world.crm.replace("fake-secret", "secret-value");
    let said = run(&world.billing, &wrong);
    assert!(said.contains("source_unreachable"), "{said}");
    assert!(!said.contains("secret-value"), "{said}");
    // A live key is refused before anything is sent.
    let said = run("sk_live_this_is_secret", &world.crm);
    assert!(said.contains("test key"), "{said}");
    assert!(!said.contains("this_is_secret"), "{said}");
    // So is a login over plain http to anywhere but this machine.
    let said = run("http://example.com?key=sk_test_this_is_secret", &world.crm);
    assert!(said.contains("https"), "{said}");
    assert!(!said.contains("this_is_secret"), "{said}");
}

#[test]
fn a_model_without_identity_keeps_each_row_its_own() {
    let world = World::new("noidentity");
    world.seed("first");
    let dir = world.raw.join("model");
    std::fs::create_dir_all(&dir).unwrap();
    let ontology = std::fs::read_to_string(repo().join("samples/crm/ontology.yaml")).unwrap().replace("\r\n", "\n");
    let without = ontology.replace("    identity:\n      - [account_number]\n      - [email]\n", "");
    assert_ne!(ontology, without);
    std::fs::write(dir.join("ontology.yaml"), without).unwrap();
    copy_the_rest_of_the_model(&dir);
    let verdict = world.sync_model(&dir);
    assert_eq!(verdict["ok"], true, "{verdict}");
    let mut store = world.store();
    assert_eq!(count(&mut store, "SELECT count(*) FROM objects.\"Customer\""), 16, "{verdict}");
    assert_eq!(verdict["sync"]["types"]["Customer"]["merged"], 0);
    assert_eq!(verdict["sync"]["types"]["Customer"]["quarantined"], 0);
}

#[test]
fn records_folding_together_keep_everything_sepia_owns() {
    let world = World::new("three");
    // The sample's model, with two properties only Sepia sets.
    let dir = world.raw.join("model");
    std::fs::create_dir_all(&dir).unwrap();
    let ontology = std::fs::read_to_string(repo().join("samples/crm/ontology.yaml")).unwrap().replace("\r\n", "\n");
    let anchor = "      name:\n        type: string\n        required: true\n        personal: true\n        meaning: \"The firm's name.\"\n";
    let added = format!("{anchor}      note_a: {{ type: string, meaning: \"One note.\" }}\n      note_b: {{ type: string, meaning: \"Another note.\" }}\n");
    assert!(ontology.contains(anchor));
    std::fs::write(dir.join("ontology.yaml"), ontology.replacen(anchor, &added, 1)).unwrap();
    copy_the_rest_of_the_model(&dir);

    world.seed("three_apart");
    let first = world.sync_model(&dir);
    assert_eq!(first["ok"], true, "{first}");
    let mut store = world.store();
    let ids: Vec<String> = store.query("SELECT _id FROM objects.\"Customer\" ORDER BY _id", &[]).unwrap().iter().map(|r| r.get(0)).collect();
    assert_eq!(ids.len(), 3);
    // The two that will be folded away each hold something only Sepia knows.
    store.execute("UPDATE objects.\"Customer\" SET note_a = 'from the second' WHERE _id = $1", &[&ids[1]]).unwrap();
    store.execute("UPDATE objects.\"Customer\" SET note_b = 'from the third' WHERE _id = $1", &[&ids[2]]).unwrap();

    world.seed("three_together");
    let second = world.sync_model(&dir);
    assert_eq!(second["ok"], true, "{second}");
    assert_eq!(second["sync"]["records_folded"], 2, "{second}");
    assert_eq!(count(&mut store, "SELECT count(*) FROM objects.\"Customer\""), 1);
    let row = store.query_one("SELECT _id, note_a, note_b, name FROM objects.\"Customer\"", &[]).unwrap();
    assert_eq!(row.get::<_, String>(0), ids[0], "the lowest of equally old IDs stays");
    assert_eq!(row.get::<_, Option<String>>(1).as_deref(), Some("from the second"));
    assert_eq!(row.get::<_, Option<String>>(2).as_deref(), Some("from the third"));
    assert_eq!(row.get::<_, String>(3), "Ivy Holdings");
    assert_eq!(count(&mut store, "SELECT count(*) FROM sepia.merges"), 2);
    assert_eq!(count(&mut store, &format!("SELECT count(*) FROM sepia.identity WHERE object_id = '{}'", ids[0])), 3);
}

/// A person cleared for everything in the crm sample, on an engine over the world's store.
pub(crate) fn reviewer<'c>(world: &World, compiled: &'c sepia_ontology::Compiled) -> (sepia_engine::Engine<'c>, sepia_engine::Actor) {
    let mut engine = sepia_engine::Engine::open(compiled, &world.store).unwrap();
    let token = sepia_engine::actors::add(&mut world.store(), &compiled.ontology, "lena", "person", "restricted", &["sales".to_string(), "finance".to_string()], None).unwrap();
    let actor = engine.authenticate(&token).unwrap();
    (engine, actor)
}

fn open_pairs(client: &mut Client) -> Vec<(String, String, String)> {
    client
        .query(
            "SELECT a.name, b.name, d.reasons::text FROM sepia.duplicates d JOIN objects.\"Customer\" a ON a._id = d.a_id JOIN objects.\"Customer\" b ON b._id = d.b_id
             WHERE d.state = 'open' ORDER BY 1, 2",
            &[],
        )
        .unwrap()
        .iter()
        .map(|r| (r.get(0), r.get(1), r.get(2)))
        .collect()
}

#[test]
fn near_matches_are_suggested_and_a_merge_or_its_undoing_lasts_through_the_next_sync() {
    let world = World::new("near");
    world.seed("first");
    world.sync();
    world.seed("second");
    let second = world.sync();
    assert_eq!(second["records_folded"], 1, "Dune folds into Evergreen: {second}");
    world.seed("near");
    let near = world.sync();
    let mut store = world.store();

    // Nordkamm's account numbers are written two ways, so the sync keeps two records and Sepia suggests them, and
    // Halvorsen's names are alike. Kestrel Marine and Kestrel Mining look alike, but their emails say they're two.
    let pairs = open_pairs(&mut store);
    let names: Vec<(String, String)> = pairs.iter().map(|(a, b, _)| (a.clone(), b.clone())).collect();
    let pair = |a: &str, b: &str| names.iter().any(|(x, y)| (x == a && y == b) || (x == b && y == a));
    assert!(pair("Nordkamm GmbH", "Nordkamm"), "{pairs:?} {near}");
    assert!(pair("Halvorsen Shipping AS", "Halvorsen Shiping AS"), "{pairs:?}");
    assert!(!names.iter().any(|(a, b)| a.starts_with("Kestrel") || b.starts_with("Kestrel")), "{pairs:?}");
    assert_eq!(pairs.len(), 2, "nothing else in the story looks alike: {pairs:?}");
    let nordkamm = pairs.iter().find(|(a, _, _)| a.starts_with("Nordkamm")).unwrap();
    assert!(nordkamm.2.contains("\"identifier\"") && nordkamm.2.contains("account_number"), "{nordkamm:?}");
    assert!(!nordkamm.2.contains("4410"), "what matched is kept, never a value: {nordkamm:?}");
    assert_eq!(near["duplicates"]["Customer"]["new"], 2, "{near}");

    let id_of = |store: &mut Client, name: &str| text_of(store, &format!("SELECT d.id::text FROM sepia.duplicates d JOIN objects.\"Customer\" a ON a._id IN (d.a_id, d.b_id) WHERE a.name = '{name}' AND d.state = 'open'")).unwrap().parse::<i64>().unwrap();
    let nordkamm_id = id_of(&mut store, "Nordkamm");
    let halvorsen_id = id_of(&mut store, "Halvorsen Shiping AS");
    let inputs = sepia_ontology::read_dir(&repo().join("samples/crm")).unwrap();
    let compiled = sepia_ontology::compile_full(&inputs).unwrap_or_else(|o| panic!("{:#?}", o.errors));
    let (mut engine, lena) = reviewer(&world, &compiled);
    let merged = engine.call(&lena, "decide_duplicate", &serde_json::json!({ "id": nordkamm_id, "decision": "merge" }));
    assert_eq!(merged["state"], "confirmed", "{merged}");
    let rejected = engine.call(&lena, "decide_duplicate", &serde_json::json!({ "id": halvorsen_id, "decision": "reject" }));
    assert_eq!(rejected["state"], "rejected", "{rejected}");
    let kept = merged["object"].as_str().unwrap().trim_start_matches("Customer/").to_string();
    assert_eq!(count(&mut store, "SELECT count(*) FROM objects.\"Customer\" WHERE name LIKE 'Nordkamm%'"), 1);

    // The merge the sync made from an exact identity, when Dune turned out to be Evergreen, is undone. They first
    // appeared together, so the lower id stayed: billing's Dune, with sales' Evergreen folded into it.
    let survivor = customer_by_email(&mut store, "eve@evergreen.example");
    let folded = text_of(&mut store, &format!("SELECT from_id FROM sepia.merges WHERE object_type = 'Customer' AND into_id = '{survivor}'")).unwrap();
    assert!(folded.starts_with("crm:") && survivor.starts_with("billing:"), "{folded} into {survivor}");
    let undone = engine.call(&lena, "undo_merge", &serde_json::json!({ "object": format!("Customer/{survivor}"), "merged": folded }));
    assert!(undone.get("error").is_none(), "{undone}");
    assert_eq!(undone["values_restored"], true, "the sync kept what undoing it needs: {undone}");
    assert_eq!(text_of(&mut store, &format!("SELECT name FROM objects.\"Customer\" WHERE _id = '{folded}'")).as_deref(), Some("Evergreen"));
    assert_eq!(text_of(&mut store, &format!("SELECT name FROM objects.\"Customer\" WHERE _id = '{survivor}'")).as_deref(), Some("Dune Inc"), "billing's own name, kept beside the one that won");
    assert_eq!(count(&mut store, &format!("SELECT count(*) FROM sepia.links WHERE from_type = 'Opportunity' AND to_id = '{folded}'")), 1, "its opportunity is back");
    assert_eq!(count(&mut store, &format!("SELECT count(*) FROM sepia.links WHERE from_type = 'Invoice' AND to_id = '{survivor}'")), 1, "and Dune keeps its invoice");

    // The next sync keeps the person's merge, keeps the undone pair apart though their rows still match exactly, and
    // suggests neither the rejected pair nor the undone one again.
    let after = world.sync();
    assert_eq!(after["records_folded"], 0, "{after}");
    assert_eq!(count(&mut store, "SELECT count(*) FROM objects.\"Customer\" WHERE name LIKE 'Nordkamm%'"), 1, "{after}");
    assert_eq!(count(&mut store, &format!("SELECT count(*) FROM sepia.identity WHERE object_type = 'Customer' AND object_id = '{kept}'")), 2);
    assert_eq!(count(&mut store, &format!("SELECT count(*) FROM objects.\"Customer\" WHERE _id IN ('{folded}', '{survivor}')")), 2, "{after}");
    assert_eq!(text_of(&mut store, &format!("SELECT name FROM objects.\"Customer\" WHERE _id = '{survivor}'")).as_deref(), Some("Dune Inc"), "its values are what its own rows say");
    assert_eq!(text_of(&mut store, &format!("SELECT name FROM objects.\"Customer\" WHERE _id = '{folded}'")).as_deref(), Some("Evergreen"));
    assert_eq!(count(&mut store, &format!("SELECT count(*) FROM sepia.links WHERE from_type = 'Opportunity' AND to_id = '{folded}'")), 1, "{after}");
    assert!(open_pairs(&mut store).is_empty(), "{:?} {after}", open_pairs(&mut store));
    assert_eq!(text_of(&mut store, &format!("SELECT state FROM sepia.duplicates WHERE id = {halvorsen_id}")).as_deref(), Some("rejected"));

    // Undoing the person's merge keeps that pair apart too.
    let folded = merged["merged"].as_str().unwrap().to_string();
    let undone = engine.call(&lena, "undo_merge", &serde_json::json!({ "object": merged["object"], "merged": folded }));
    assert!(undone.get("error").is_none(), "{undone}");
    let last = world.sync();
    assert_eq!(count(&mut store, "SELECT count(*) FROM objects.\"Customer\" WHERE name LIKE 'Nordkamm%'"), 2, "{last}");
    assert!(open_pairs(&mut store).is_empty(), "{:?}", open_pairs(&mut store));
    assert_eq!(last["records_folded"], 0);
}
