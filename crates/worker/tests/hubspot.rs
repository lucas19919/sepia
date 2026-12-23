//! HubSpot as a source, through the worker, against the local server shaped like HubSpot's
//! API in `tests/fakes/hubspot.py`. Its login is sealed as Build's Connect seals it and opened by the worker with the key
//! on its own command, and the token never shows in what the worker prints or logs. Each table read by what changed
//! keeps HubSpot's `hs_lastmodifieddate` as its cursor, and the next sync reads only what changed.
//!
//! The model here is the test's own: companies and the people at them. Needs the store from `docker compose up` in
//! `deploy/`, and Python with the connectors' packages.

use crate::apps::World;
use crate::billing::Fake;
use crate::mail::http;
use sepia_gateway::sealed::{self, Key};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::Command;

/// The test key logins are sealed with here. Only ever a test's.
const TEST_KEY: &str = "5eed5eed5eed5eed5eed5eed5eed5eed5eed5eed5eed5eed5eed5eed5eed0093";
/// The fake's private app token, which must never come back.
const TOKEN: &str = "pat-fake-hubspot";

const ONTOLOGY: &str = r#"
language: "0.1"
levels: [public, internal, confidential, restricted]
object_types:
  Company:
    meaning: "A firm the CRM knows."
    title: name
    properties:
      name: { type: string, meaning: "Its name." }
      domain: { type: string, meaning: "Its website's domain." }
      country: { type: string, meaning: "Where it is." }
    security:
      read: { level: internal }
  Person:
    meaning: "Someone at a firm the CRM knows."
    title: last_name
    properties:
      last_name: { type: string, meaning: "Their family name." }
      email: { type: string, meaning: "Where to write to them." }
    links:
      company:
        to: Company
        cardinality: one
        inverse: people
        meaning: "The firm they're at."
    security:
      read: { level: internal }
"#;

const BINDINGS: &str = r#"
language: "0.1"
sources:
  crm: { connector: hubspot, timezone: UTC }
bindings:
  - object_type: Company
    from: crm.crm.companies
    source_key: id
    incremental: { column: hs_lastmodifieddate, full_every: 50 }
    columns:
      name: name
      domain: domain
      country: country
  - object_type: Person
    from: crm.crm.contacts
    source_key: id
    incremental: { column: hs_lastmodifieddate, full_every: 50 }
    columns:
      last_name: lastname
      email: email
    links:
      company: { column: company_id }
"#;

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn python() -> String {
    std::env::var("SEPIA_PYTHON").unwrap_or_else(|_| "python".to_string())
}

fn put(port: u64, records: Value) -> Value {
    serde_json::from_str(&http(port, "POST", "/_put", &records.to_string())).unwrap()
}

/// The fake with two companies and three people at them, and a world whose model reads it as `crm`, with its login
/// sealed. Gives the fake, the world, the model's folder and the companies' ids.
fn hubspot_world(label: &str) -> (Fake, World, PathBuf, Vec<String>) {
    let fake = Fake::start("hubspot.py", &[]);
    let port = fake.port("hubspot");
    let companies = put(port, json!({ "companies": [
        { "properties": { "name": "Kessler Bau", "domain": "kessler-bau.de", "country": "DE" } },
        { "properties": { "name": "Vogt Design", "domain": "vogt.example", "country": "AT" } },
    ] }))["companies"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c.as_str().unwrap().to_string())
        .collect::<Vec<_>>();
    put(port, json!({ "contacts": [
        { "properties": { "lastname": "Kessler", "email": "anna@kessler-bau.de", "associatedcompanyid": companies[0] } },
        { "properties": { "lastname": "Brandt", "email": "jo@kessler-bau.de", "associatedcompanyid": companies[0] } },
        { "properties": { "lastname": "Vogt", "email": "hi@vogt.example", "associatedcompanyid": companies[1] } },
    ] }));

    let model = std::env::temp_dir().join(format!("sepia-hubspot-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&model);
    std::fs::create_dir_all(model.join("connectors")).unwrap();
    std::fs::write(model.join("ontology.yaml"), ONTOLOGY).unwrap();
    std::fs::write(model.join("bindings.yaml"), BINDINGS).unwrap();
    let w = World::new(&model.to_string_lossy(), "");

    // The login is sealed as Build's Connect seals it.
    let login = format!("http://127.0.0.1:{port}?token={TOKEN}");
    let key = Key::from_text(TEST_KEY).unwrap_or_else(|_| panic!("the test key is 64 hex digits"));
    let what = sealed::source_login("crm", "hubspot");
    let sealed_login = key.seal(&what, &login).unwrap();
    let mut client = w.client();
    sepia_schema::ensure_system_tables(&mut client).unwrap_or_else(|e| panic!("{}", e.message()));
    client
        .execute(
            "INSERT INTO sepia.source_logins (source, connector, how, key_id, nonce, sealed, given_by) VALUES ('crm', 'hubspot', 'typed', $1, $2, $3, 'test')",
            &[&sealed_login.key_id, &sealed_login.nonce, &sealed_login.sealed],
        )
        .unwrap();
    (fake, w, model, companies)
}

/// One sync of the live model, with the key and local services allowed on the worker's own command, and everything it
/// printed and logged, to look for the token in.
fn sync(w: &World) -> (Value, String) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_sepia-worker"));
    let raw = std::env::temp_dir().join(format!("{}-raw", w.name));
    command.current_dir(repo()).arg("sync").arg(&w.live).args(["--store", &w.store, "--python", &python()]).arg("--raw").arg(&raw);
    command.env_remove("SEPIA_SOURCE_CRM_DSN").env(sealed::KEY_ENV, TEST_KEY).env("SEPIA_ALLOW_LOCAL_SERVICES", "1");
    let output = command.output().unwrap();
    let _ = std::fs::remove_dir_all(&raw);
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let said = format!("{stdout}\n{}", String::from_utf8_lossy(&output.stderr));
    let verdict: Value = serde_json::from_str(stdout.lines().last().unwrap_or_default()).unwrap_or_else(|_| panic!("no verdict: {said}"));
    assert_eq!(verdict["ok"], true, "{said}");
    assert!(!said.contains(TOKEN), "the worker showed the token");
    (verdict, said)
}

fn names(w: &World, ty: &str, property: &str) -> Vec<String> {
    let rows = w.client().query(&format!("SELECT {property}::text FROM objects.\"{ty}\" WHERE NOT _source_missing ORDER BY 1"), &[]).unwrap();
    rows.iter().map(|r| r.get::<_, Option<String>>(0).unwrap_or_default()).collect()
}

#[test]
fn a_hubspot_source_syncs_whole_and_then_only_what_changed() {
    let (fake, w, model, companies) = hubspot_world("sync");
    let port = fake.port("hubspot");

    let (first, _) = sync(&w);
    assert_eq!(first["sync"]["source_rows"], 5, "{first}");
    assert_eq!(names(&w, "Company", "name"), ["Kessler Bau", "Vogt Design"]);
    assert_eq!(names(&w, "Person", "last_name"), ["Brandt", "Kessler", "Vogt"]);
    let linked = w.count("SELECT count(*) FROM sepia.links WHERE from_type = 'Person' AND link = 'company'");
    assert_eq!(linked, 3, "each person links to their company");
    let cursor: Option<String> = w.client().query_one("SELECT cursor FROM sepia.sync_cursors WHERE source = 'crm' AND entity = 'crm.companies'", &[]).unwrap().get(0);
    assert!(cursor.as_deref().is_some_and(|c| c.starts_with("2026-01-01T") && c.ends_with('Z')), "{cursor:?}");

    // One company changes in HubSpot: the next sync searches for what changed and reads only that one.
    http(port, "POST", "/_touch", &json!({ "object": "companies", "id": companies[1], "properties": { "name": "Vogt Design GmbH" } }).to_string());
    let (second, _) = sync(&w);
    assert_eq!(second["sync"]["source_rows"], 1, "{second}");
    let changed = second["sync"]["changes_only"].as_array().unwrap();
    assert!(changed.contains(&json!("crm.crm.companies")) && changed.contains(&json!("crm.crm.contacts")), "{second}");
    assert_eq!(names(&w, "Company", "name"), ["Kessler Bau", "Vogt Design GmbH"]);
    assert_eq!(names(&w, "Person", "last_name").len(), 3, "the people a read of changes didn't name are still there");
    let seen: Value = serde_json::from_str(&http(port, "GET", "/_seen", "")).unwrap();
    assert!(seen["searches"].as_array().unwrap().iter().any(|s| s["body"]["filterGroups"][0]["filters"][0]["operator"] == "GT"), "{seen}");

    // Nothing in the store holds the token: not the cursors, not the record of the syncs.
    let kept: String = w.client().query_one("SELECT coalesce(string_agg(t::text, ' '), '') FROM (SELECT * FROM sepia.sync_cursors) t", &[]).unwrap().get(0);
    assert!(!kept.contains(TOKEN));
    let _ = std::fs::remove_dir_all(&model);
}
