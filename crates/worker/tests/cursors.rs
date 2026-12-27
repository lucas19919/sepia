//! Incremental syncs and token refresh, through the worker: each source table read by what
//! changed keeps the cursor its connector gave in `sepia.sync_cursors`, the next sync passes it back and reads only
//! what changed, and a cursor the system no longer knows makes the connector read the table whole, which the sync says.
//! A refresh token the system rotates is sealed again in the source's login under `SEPIA_SECRETS_KEY`, and never shows
//! in what the worker prints or logs.
//!
//! On two systems with different cursors: Stripe's events, and Salesforce's `SystemModstamp`, both the fakes in
//! `tests/fakes/apis.py`. Needs the store from `docker compose up` in `deploy/`, and Python with the connectors'
//! packages. The sources are `cz_...`, and their logins are given on the worker's own command, never set for the binary.

use crate::billing::Fake;
use crate::store;
use postgres::{Client, NoTls};
use sepia_gateway::sealed::{self, Key};
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::Command;

/// The test key logins are sealed with here. Only ever a test's.
const TEST_KEY: &str = "5eed5eed5eed5eed5eed5eed5eed5eed5eed5eed5eed5eed5eed5eed5eed0092";

const ONTOLOGY: &str = r#"
language: "0.1"
levels: [public, internal]
object_types:
  Payer:
    meaning: "Someone the billing system charges."
    title: name
    properties:
      name: { type: string, meaning: "Their name." }
      email: { type: string, meaning: "Where their invoices go." }
      domain: { type: string, meaning: "The part of their address after the @." }
    security:
      read: { level: internal }
  Person:
    meaning: "Someone the CRM knows."
    title: last_name
    properties:
      last_name: { type: string, meaning: "Their family name." }
      email: { type: string, meaning: "Where to write to them." }
    security:
      read: { level: internal }
"#;

const BILLING: &str = r#"
language: "0.1"
sources:
  cz_billing: { connector: stripe, timezone: UTC }
bindings:
  - object_type: Payer
    from: cz_billing.v1.customers
    source_key: id
    incremental: { column: created, full_every: 50 }
    columns:
      name: name
      email: email
      domain: email_domain
"#;

const CRM: &str = r#"
language: "0.1"
sources:
  cz_crm: { connector: salesforce, timezone: UTC }
bindings:
  - object_type: Person
    from: cz_crm.sobjects.Contact
    source_key: Id
    incremental: { column: SystemModstamp, full_every: 50 }
    columns:
      last_name: LastName
      email: Email
"#;

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn python() -> String {
    std::env::var("SEPIA_PYTHON").unwrap_or_else(|_| "python".to_string())
}

/// Asks a fake, with a header when it wants one, and gives the body of its answer.
fn ask(port: u64, method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> String {
    let mut stream = TcpStream::connect(("127.0.0.1", port as u16)).unwrap();
    let extra: String = headers.iter().map(|(k, v)| format!("{k}: {v}\r\n")).collect();
    write!(stream, "{method} {path} HTTP/1.0\r\n{extra}Content-Length: {}\r\n\r\n{body}", body.len()).unwrap();
    let mut reply = String::new();
    stream.read_to_string(&mut reply).unwrap();
    reply.split("\r\n\r\n").nth(1).unwrap_or_default().to_string()
}

/// A store, a model reading one source, and the worker's own environment for it.
struct World {
    name: String,
    store: String,
    root: PathBuf,
    env: Vec<(String, String)>,
}

impl World {
    fn new(label: &str, bindings: &str, env: Vec<(String, String)>) -> Self {
        let (name, store) = store::empty(&format!("cursors_{label}"));
        let root = std::env::temp_dir().join(format!("sepia-cursors-{label}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("model")).unwrap();
        std::fs::write(root.join("model/ontology.yaml"), ONTOLOGY).unwrap();
        std::fs::write(root.join("model/bindings.yaml"), bindings).unwrap();
        Self { name, store, root, env }
    }

    /// One sync, and everything the worker printed and logged, to look for secrets in.
    fn sync(&self) -> (Value, String) {
        let mut command = Command::new(env!("CARGO_BIN_EXE_sepia-worker"));
        command.current_dir(repo()).arg("sync").arg(self.root.join("model")).args(["--store", &self.store, "--python", &python()]).arg("--raw").arg(self.root.join("raw"));
        command.env_remove("SEPIA_SOURCE_CZ_BILLING_DSN").env_remove("SEPIA_SOURCE_CZ_CRM_DSN").env_remove(sealed::KEY_ENV).env_remove(sealed::KEY_FILE_ENV).env("SEPIA_ALLOW_LOCAL_SERVICES", "1");
        for (k, v) in &self.env {
            command.env(k, v);
        }
        let output = command.output().unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout).to_string();
        let said = format!("{stdout}\n{}", String::from_utf8_lossy(&output.stderr));
        let verdict: Value = serde_json::from_str(stdout.lines().last().unwrap_or_default()).unwrap_or_else(|_| panic!("no verdict: {said}"));
        assert_eq!(verdict["ok"], true, "{said}");
        (verdict, said)
    }

    fn client(&self) -> Client {
        Client::connect(&self.store, NoTls).unwrap()
    }

    fn cursor(&self, source: &str, entity: &str) -> (String, Option<String>, i32, bool) {
        let row = self
            .client()
            .query_one("SELECT track, cursor, reads_since_full, expired_at IS NOT NULL FROM sepia.sync_cursors WHERE source = $1 AND entity = $2", &[&source, &entity])
            .unwrap();
        (row.get(0), row.get(1), row.get(2), row.get(3))
    }

    fn records(&self, ty: &str, property: &str) -> Vec<(String, Option<String>)> {
        let mut client = self.client();
        let rows = client.query(&format!("SELECT _id::text, {property}::text FROM objects.\"{ty}\" WHERE NOT _source_missing ORDER BY _id"), &[]).unwrap();
        rows.iter().map(|r| (r.get(0), r.get(1))).collect()
    }
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
        store::drop(&self.name);
    }
}

fn stats(verdict: &Value) -> &Value {
    &verdict["sync"]
}

#[test]
fn a_second_sync_reads_only_what_changed_and_an_expired_cursor_reads_whole() {
    let fake = Fake::start("apis.py", &[]);
    let port = fake.port("stripe");
    let put = json!({ "customers": [
        { "id": "cus_1", "name": "Kessler Bau", "email": "anna@kessler-bau.de", "created": 1767225601 },
        { "id": "cus_2", "name": "Vogt Design", "email": "hi@vogt.example", "created": 1767225602 },
        { "id": "cus_3", "name": "Brandt", "email": "office@brandt.example", "created": 1767225603 },
    ] });
    ask(port, "POST", "/_put", &[], &put.to_string());
    let w = World::new("stripe", BILLING, vec![("SEPIA_SOURCE_CZ_BILLING_DSN".into(), format!("http://127.0.0.1:{port}?key=sk_test_fake"))]);

    // The first sync reads the table whole and keeps Stripe's cursor. Stripe was busy twice, and was asked again.
    ask(port, "POST", "/_busy", &[], r#"{"times": 2}"#);
    let (first, _) = w.sync();
    assert_eq!(stats(&first)["source_rows"], 3, "{first}");
    let (track, cursor, reads, expired) = w.cursor("cz_billing", "v1.customers");
    let mark: Value = serde_json::from_str(cursor.as_deref().unwrap()).unwrap();
    assert_eq!(track, "created");
    assert!(mark["event"].as_str().unwrap().starts_with("evt_"), "{mark}");
    assert_eq!((reads, expired), (0, false));
    let seen: Value = serde_json::from_str(&ask(port, "GET", "/_seen", &[], "")).unwrap();
    assert_eq!(seen["turned_away"], 2);
    assert_eq!(w.records("Payer", "domain").len(), 3);

    // One customer changes: the next sync reads only that one, and the other two stay.
    let auth = [("Authorization", "Bearer sk_test_fake"), ("Content-Type", "application/x-www-form-urlencoded")];
    ask(port, "POST", "/v1/customers/cus_2", &auth, "email=billing%40vogt-design.example");
    let (second, _) = w.sync();
    assert_eq!(stats(&second)["source_rows"], 1, "{second}");
    assert_eq!(stats(&second)["changes_only"], json!(["cz_billing.v1.customers"]), "{second}");
    assert!(stats(&second).get("cursors_expired").is_none_or(Value::is_null), "{second}");
    let payers = w.records("Payer", "email");
    assert_eq!(payers.len(), 3, "a read of changes adds to the table: {payers:?}");
    assert!(payers.iter().any(|(_, e)| e.as_deref() == Some("billing@vogt-design.example")), "{payers:?}");
    assert!(w.records("Payer", "domain").iter().any(|(_, d)| d.as_deref() == Some("vogt-design.example")));
    let (_, cursor2, reads, _) = w.cursor("cz_billing", "v1.customers");
    assert_ne!(cursor2, cursor);
    assert_eq!(reads, 1);

    // Stripe lets its events go after thirty days: the next sync reads the table whole, replaces it, and says why.
    ask(port, "POST", "/_forget_events", &[], "{}");
    ask(port, "DELETE", "/v1/customers/cus_3", &auth[..1], "");
    let (third, _) = w.sync();
    assert_eq!(stats(&third)["source_rows"], 2, "{third}");
    assert_eq!(stats(&third)["cursors_expired"], json!(["cz_billing.v1.customers"]), "{third}");
    assert_eq!(stats(&third)["changes_only"], json!([]), "{third}");
    assert_eq!(w.records("Payer", "email").len(), 2, "a whole read removes what's gone");
    let (_, _, reads, expired) = w.cursor("cz_billing", "v1.customers");
    assert_eq!((reads, expired), (0, true));
}

#[test]
fn a_rotated_refresh_token_is_sealed_again_and_never_shown() {
    let fake = Fake::start("apis.py", &[]);
    let port = fake.port("salesforce");
    let token = "Bearer fake-access-token";
    for name in ["Ada", "Bea", "Cem"] {
        ask(port, "POST", "/services/data/v60.0/sobjects/Contact", &[("Authorization", token)], &json!({ "LastName": name }).to_string());
    }
    ask(port, "POST", "/_rotate", &[], r#"{"on": true}"#);
    let mut w = World::new("salesforce", CRM, vec![(sealed::KEY_ENV.into(), TEST_KEY.into())]);
    // The login is sealed as Build's Connect seals it, and the worker opens it with the key on its own command.
    let login = format!("http://127.0.0.1:{port}?refresh_token=fake-refresh-token&client_id=fake-client&client_secret=fake-secret");
    let key = Key::from_text(TEST_KEY).unwrap_or_else(|_| panic!("the test key is 64 hex digits"));
    let what = sealed::source_login("cz_crm", "salesforce");
    let sealed_login = key.seal(&what, &login).unwrap();
    let mut client = w.client();
    sepia_schema::ensure_system_tables(&mut client).unwrap_or_else(|e| panic!("{}", e.message()));
    client
        .execute(
            "INSERT INTO sepia.source_logins (source, connector, how, key_id, nonce, sealed, given_by) VALUES ('cz_crm', 'salesforce', 'signed_in', $1, $2, $3, 'test')",
            &[&sealed_login.key_id, &sealed_login.nonce, &sealed_login.sealed],
        )
        .unwrap();
    let opened = |client: &mut Client| -> String {
        let row = client.query_one("SELECT key_id, nonce, sealed FROM sepia.source_logins WHERE source = 'cz_crm'", &[]).unwrap();
        key.open(&what, &sealed::Sealed { key_id: row.get(0), nonce: row.get(1), sealed: row.get(2) }).expect("it opens with the key")
    };
    let secrets = |port: u64| -> Vec<String> {
        let seen: Value = serde_json::from_str(&ask(port, "GET", "/_seen", &[], "")).unwrap();
        let mut all: Vec<String> = seen["every_refresh"].as_array().unwrap().iter().map(|t| t.as_str().unwrap().to_string()).collect();
        all.push("fake-secret".into());
        all
    };

    let (first, said) = w.sync();
    assert_eq!(stats(&first)["source_rows"], 3, "{first}");
    let every = secrets(port);
    assert!(every.len() >= 2, "Salesforce rotated the token: {every:?}");
    let newest = every.iter().rev().find(|t| t.starts_with("rotated-")).unwrap().clone();
    let kept = opened(&mut client);
    assert!(kept.contains(&format!("refresh_token={newest}")), "the rotated token is what's sealed now");
    assert!(kept.starts_with(&format!("http://127.0.0.1:{port}?")) && kept.contains("client_id=fake-client"), "only the token changed");
    for secret in &every {
        assert!(!said.contains(secret.as_str()), "the worker showed a secret");
    }
    let (_, cursor, _, _) = w.cursor("cz_crm", "sobjects.contact");
    assert!(cursor.as_deref().is_some_and(|c| c.starts_with("2026-01-01T")), "{cursor:?}");

    // The old token no longer works. The next sync signs in with the sealed one, which rotates again, and reads only
    // the contact that changed.
    let contacts: Value = serde_json::from_str(&ask(port, "GET", "/services/data/v60.0/query?q=SELECT+Id%2C+LastName+FROM+Contact", &[("Authorization", token)], "")).unwrap();
    let bea = contacts["records"].as_array().unwrap().iter().find(|r| r["LastName"] == "Bea").map(|r| r["Id"].as_str().unwrap().to_string()).unwrap();
    ask(port, "PATCH", &format!("/services/data/v60.0/sobjects/Contact/{bea}"), &[("Authorization", token)], r#"{"Email": "bea@example.com"}"#);
    // This time the key is in a file, as the trial install keeps the one it makes. The login opens with it, and the
    // rotated token is sealed with it again.
    let key_file = w.root.join("secrets-key");
    std::fs::write(&key_file, format!("{TEST_KEY}\n")).unwrap();
    w.env = vec![(sealed::KEY_FILE_ENV.into(), key_file.display().to_string())];
    let (second, said) = w.sync();
    assert!(!said.contains(TEST_KEY), "the worker showed the key");
    assert_eq!(stats(&second)["source_rows"], 1, "{second}");
    assert_eq!(stats(&second)["changes_only"], json!(["cz_crm.sobjects.Contact"]), "{second}");
    let every = secrets(port);
    let kept = opened(&mut client);
    let newest = every.iter().rev().find(|t| t.starts_with("rotated-")).unwrap();
    assert!(kept.contains(&format!("refresh_token={newest}")), "the newest rotation is sealed");
    for secret in &every {
        assert!(!said.contains(secret.as_str()), "the worker showed a secret");
    }
    // Nothing else in the store holds a token: the sync's record and the cursors are plain.
    let record: String = client.query_one("SELECT coalesce(string_agg(t::text, ' '), '') FROM (SELECT * FROM sepia.sync_cursors) t", &[]).unwrap().get(0);
    for secret in &every {
        assert!(!record.contains(secret.as_str()));
    }
}

#[test]
fn a_rotation_the_worker_cant_keep_says_why_without_the_token() {
    let fake = Fake::start("apis.py", &[]);
    let port = fake.port("salesforce");
    ask(port, "POST", "/_rotate", &[], r#"{"on": true}"#);
    // The login comes from the variable, which Sepia can't change, so the rotated token can't be kept.
    let login = format!("http://127.0.0.1:{port}?refresh_token=fake-refresh-token&client_id=fake-client&client_secret=fake-secret");
    let w = World::new("variable", CRM, vec![("SEPIA_SOURCE_CZ_CRM_DSN".into(), login)]);
    let (_, said) = w.sync();
    assert!(said.contains("SEPIA_SOURCE_CZ_CRM_DSN") && said.contains("new refresh token"), "{said}");
    let seen: Value = serde_json::from_str(&ask(port, "GET", "/_seen", &[], "")).unwrap();
    for secret in seen["every_refresh"].as_array().unwrap() {
        assert!(!said.contains(secret.as_str().unwrap()), "the worker showed a secret");
    }
}
