//! Sources. Needs `docker compose up` in `deploy/`. The `sx_` names are this suite's alone, since logins are in the
//! environment every test shares. Rosa is cleared for everything and has Build; Olga has only Build, Ivo only the
//! clearance, Dana neither. `SECRET-7`, `hunter2pass` and the sealed `sealedhunter9` must never come back.

use crate::store;
use postgres::{Client, NoTls};
use sepia_engine::{Actor, Engine, actors, logins, manager, peers, signing_in, tools};
use sepia_gateway::sealed::{self, Key};
use sepia_ontology::{Compiled, Inputs, compile_full};
use serde_json::{Value, json};

const MODEL: &str = r#"
language: "0.1"
levels: [public, internal, confidential, restricted]
compartments: [finance]
object_types:
  Invoice:
    meaning: "A bill we sent."
    title: number
    properties:
      number: { type: string, required: true, meaning: "Its number." }
    security:
      read: { level: internal }
  Entry:
    meaning: "An entry on a list."
    title: name
    properties:
      name: { type: string, required: true, meaning: "Who it names." }
    security:
      read: { level: internal }
  Match:
    meaning: "An invoice whose number is on a list, joined from both."
    title: number
    properties:
      number: { type: string, required: true, meaning: "The invoice's number." }
    security:
      read: { level: internal }
  Posting:
    meaning: "A line in the ledger."
    title: ref
    properties:
      ref: { type: string, required: true, meaning: "Its reference." }
    security:
      read: { level: confidential, compartments: [finance] }
"#;

const BINDINGS: &str = r#"
language: "0.1"
sources:
  sx_erp: { connector: postgres }
  sx_lists: { connector: postgres }
  sx_ledger: { connector: postgres }
bindings:
  - object_type: Invoice
    from: sx_erp.public.invoices
    source_key: id
    incremental: { column: changed_at }
    columns:
      number: id
  - object_type: Entry
    from: sx_lists.public.entries
    source_key: id
    columns:
      name: name
  - object_type: Match
    sources: [sx_erp, sx_lists]
    query: "SELECT i.id, e.id AS entry_id FROM sx_erp.public.invoices i JOIN sx_lists.public.entries e ON e.name = i.id"
    source_key: id
    row_keys: { sx_erp: id }
    columns:
      number: { from: id, source: sx_erp }
  - object_type: Posting
    from: sx_ledger.public.postings
    source_key: id
    columns:
      ref: id
"#;

/// Two syncs: the first read everything, the last left `sx_lists` out because a column it reads is gone. What each
/// said quotes a row and a login.
const DATA: &str = r#"
INSERT INTO sepia.model_versions (version, language, model) VALUES ('{version}', '0.1', '{}');
INSERT INTO sepia.syncs (version, started_at) VALUES ('{version}', now() - interval '3 hours'), ('{version}', now() - interval '1 hour');
INSERT INTO sepia.pipeline_runs (kind, started_by, started_at, finished_at, ok, result) VALUES
  ('sync', 'schedule', now() - interval '3 hours', now() - interval '3 hours' + interval '1 minute', true,
   '{"ok": true, "sync": {"sources": {"sx_erp": {"state": "read", "rows": 40}, "sx_lists": {"state": "read", "rows": 12}, "sx_ledger": {"state": "read", "rows": 5}}}}'),
  ('sync', 'schedule', now() - interval '1 hour', now() - interval '1 hour' + interval '1 minute', true,
   '{"ok": true, "errors": [{"code": "column_gone", "source": "sx_lists", "path": "sx_lists.public.entries", "message": "The column `ids` holding SECRET-7 is gone, said postgresql://rosa:hunter2pass@db.internal/lists.", "fix": "Remove what depends on `ids`, or use one of: public.entries.id."}],
     "sync": {"sources": {"sx_erp": {"state": "read", "rows": 41}, "sx_lists": {"state": "failed"}, "sx_ledger": {"state": "not_due"}},
              "joins": [{"type": "Match", "sources": ["sx_erp", "sx_lists"], "state": "held", "because": ["sx_lists"], "why": "failed"}],
              "read_whole": [{"table": "sx_erp.public.invoices", "because": "The query of Match reads it too, and a query can''t be built from part of a table, so it''s read whole."}]}}');
INSERT INTO sepia.source_syncs (source, last_tried, last_read, rows, problems) VALUES
  ('sx_erp', now() - interval '1 hour', now() - interval '1 hour', 41, NULL),
  ('sx_lists', now() - interval '1 hour', now() - interval '3 hours', 12, '[{"code": "column_gone", "message": "The column `ids` holding SECRET-7 is gone, said postgresql://rosa:hunter2pass@db.internal/lists.", "fix": "Remove what depends on `ids`, or use one of: public.entries.id."}]'),
  ('sx_ledger', now() - interval '3 hours', now() - interval '3 hours', 5, NULL);
INSERT INTO sepia.settings (key, value) VALUES ('sync_schedule', '{"every_minutes": 60}'), ('source_schedules', '{"sx_lists": 1440}');
"#;

/// A login as a connector might quote it, set where Sepia runs.
const LOGIN: &str = "postgresql://rosa:hunter2pass@db.internal:5432/erp";

/// What must never come back: the row, the login's password, user and host.
const SECRETS: [&str; 3] = ["SECRET-7", "hunter2pass", "db.internal"];

/// The key logins are sealed with here, and a login sealed with it whose every part must never come back.
const TEST_KEY: &str = "5e9a5e9a5e9a5e9a5e9a5e9a5e9a5e9a5e9a5e9a5e9a5e9a5e9a5e9a5e9a5e9a";
const SEALED_LOGIN: &str = "postgresql://lena:sealedhunter9@vault.internal:5432/ledger";
const SEALED_SECRETS: [&str; 3] = ["sealedhunter9", "vault.internal", "lena:"];

struct Fixture {
    compiled: Compiled,
    name: String,
    dsn: String,
}

impl Fixture {
    fn new() -> Self {
        // Only these two have their logins set. Each test sets the same values, so the tests can run side by side.
        unsafe {
            std::env::set_var("SEPIA_SOURCE_SX_ERP_DSN", LOGIN);
            std::env::set_var("SEPIA_SOURCE_SX_LISTS_DSN", LOGIN);
            std::env::set_var(sealed::KEY_ENV, TEST_KEY);
        }
        let inputs = Inputs { ontology: MODEL.to_string(), bindings: Some(BINDINGS.to_string()), connectors: Vec::new() };
        let compiled = compile_full(&inputs).unwrap_or_else(|outcome| panic!("the test model doesn't compile: {:#?}", outcome.errors));
        let (name, dsn) = store::seeded("sources", &compiled.ontology, &DATA.replace("{version}", &compiled.version));
        Self { compiled, name, dsn }
    }

    fn client(&self) -> Client {
        Client::connect(&self.dsn, NoTls).unwrap()
    }

    fn engine(&self) -> Engine<'_> {
        Engine::open(&self.compiled, &self.dsn).unwrap()
    }

    fn actor(&self, e: &mut Engine<'_>, id: &str, level: &str, compartments: &[&str]) -> Actor {
        let compartments: Vec<String> = compartments.iter().map(|c| c.to_string()).collect();
        let token = actors::add(&mut self.client(), &self.compiled.ontology, id, "person", level, &compartments, None).unwrap();
        e.authenticate(&token).unwrap()
    }

    fn with_role(&self, person: &str, role: &str, spaces: &[&str]) {
        let spaces: Vec<String> = spaces.iter().map(|s| s.to_string()).collect();
        let mut client = self.client();
        client.execute("INSERT INTO sepia.roles (id, name, spaces) VALUES ($1, $1, $2) ON CONFLICT (id) DO NOTHING", &[&role, &spaces]).unwrap();
        client.execute("UPDATE sepia.actors SET role = $2 WHERE id = $1", &[&person, &role]).unwrap();
    }

    /// A worker that isn't there, so anything that needs one fails the way a missing worker does.
    fn no_worker(&self) -> manager::Worker {
        manager::Worker { program: "no-worker-here".into(), python: None, store: self.dsn.clone(), model_dir: std::env::temp_dir(), drafts_dir: None }
    }

    /// Seals a login for a source as Connect keeps it, written straight to the store.
    fn seal(&self, source: &str, connector: &str, login: &str) {
        let key = Key::from_text(TEST_KEY).unwrap_or_else(|_| panic!("the test key is 64 hex digits"));
        let sealed = key.seal(&sealed::source_login(source, connector), login).unwrap();
        self.client()
            .execute(
                "INSERT INTO sepia.source_logins (source, connector, how, key_id, nonce, sealed, given_by) VALUES ($1, $2, 'typed', $3, $4, $5, 'test')",
                &[&source, &connector, &sealed.key_id, &sealed.nonce, &sealed.sealed],
            )
            .unwrap();
    }

    fn sealed_rows(&self, source: &str) -> i64 {
        self.client().query_one("SELECT count(*) FROM sepia.source_logins WHERE source = $1", &[&source]).unwrap().get(0)
    }

    /// Everything the store keeps of checks and of the record, as one piece of text.
    fn kept(&self) -> String {
        let mut client = self.client();
        let checks: Vec<Value> = client.query("SELECT to_jsonb(c) FROM sepia.source_checks c", &[]).unwrap().iter().map(|r| r.get(0)).collect();
        let audit: Vec<Value> = client.query("SELECT to_jsonb(a) FROM sepia.audit a", &[]).unwrap().iter().map(|r| r.get(0)).collect();
        format!("{} {}", json!(checks), json!(audit))
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        store::drop(&self.name);
    }
}

fn says_nothing_secret(what: &str, text: &str) {
    for secret in SECRETS.iter().chain(SEALED_SECRETS.iter()) {
        assert!(!text.contains(secret), "{secret} reached {what}: {text}");
    }
}

fn line<'r>(reply: &'r Value, name: &str) -> &'r Value {
    reply["sources"].as_array().unwrap().iter().find(|s| s["name"] == name).unwrap_or_else(|| panic!("no {name} in {reply}"))
}

#[test]
fn each_source_reads_on_one_line_with_its_state_schedule_and_history() {
    let f = Fixture::new();
    let mut e = f.engine();
    let rosa = f.actor(&mut e, "rosa", "restricted", &["finance"]);
    let reply = e.call(&rosa, "sources", &json!({}));
    assert!(reply.get("error").is_none(), "{reply}");
    assert_eq!(reply["sources"].as_array().unwrap().len(), 3, "{reply}");

    // The ERP read cleanly at its last sync, on the model's schedule, by what changed.
    let erp = line(&reply, "sx_erp");
    assert_eq!(erp["state"], "healthy", "{erp}");
    assert_eq!(erp["connector"], "postgres");
    assert_eq!(erp["login"], json!({ "env": "SEPIA_SOURCE_SX_ERP_DSN", "set": true, "sealed": false, "from": "env", "how": null }), "only whether its login is set: {erp}");
    assert_eq!(erp["schedule"], json!({ "every_minutes": 60, "own": false }), "{erp}");
    assert_eq!(erp["rows"], 41);
    assert_eq!(erp["tables"][0]["by_change"], "changed_at", "{erp}");
    let states: Vec<&str> = erp["history"].as_array().unwrap().iter().map(|h| h["state"].as_str().unwrap()).collect();
    assert_eq!(states, ["read", "read"], "newest first: {erp}");
    assert_eq!(erp["history"][0]["rows"], 41);

    // The list was left out: it says what went wrong by its kind, with what to check, and on its own schedule.
    let lists = line(&reply, "sx_lists");
    assert_eq!(lists["state"], "failed", "{lists}");
    assert_eq!(lists["problem"]["what"], "A column the model reads is gone", "{lists}");
    assert!(lists["problem"]["check"].as_str().unwrap().contains("public.entries.id"), "the worker's own fix: {lists}");
    assert_eq!(lists["schedule"], json!({ "every_minutes": 1440, "own": true }), "{lists}");
    let states: Vec<&str> = lists["history"].as_array().unwrap().iter().map(|h| h["state"].as_str().unwrap()).collect();
    assert_eq!(states, ["failed", "read"], "{lists}");

    // The ledger's login isn't set where Sepia runs, so that's its state, whatever its last sync did.
    let ledger = line(&reply, "sx_ledger");
    assert_eq!(ledger["state"], "no_login", "{ledger}");
    assert_eq!(ledger["login"], json!({ "env": "SEPIA_SOURCE_SX_LEDGER_DSN", "set": false, "sealed": false, "from": null, "how": null }));
    assert_eq!(ledger["history"][0]["state"], "not_due", "{ledger}");

    // The connectors to add a source with, `rest` among them, each with what its login looks like.
    let connectors: Vec<&str> = reply["connectors"].as_array().unwrap().iter().map(|c| c["name"].as_str().unwrap()).collect();
    assert_eq!(connectors, ["postgres", "stripe", "salesforce", "hubspot", "shopify", "jira", "mysql", "mssql", "snowflake", "rest", "files", "lake"]);

    // Nothing a source said, and no login, is in the reply. The read is on the record.
    says_nothing_secret("the sources' lines", &reply.to_string());
    let logged: i64 = f.client().query_one("SELECT count(*) FROM sepia.audit WHERE actor_id = 'rosa' AND tool = 'sources' AND outcome = 'ok'", &[]).unwrap().get(0);
    assert_eq!(logged, 1);
}

#[test]
fn a_join_shows_on_each_of_its_sources_lines_and_says_when_it_was_held() {
    let f = Fixture::new();
    let mut e = f.engine();
    let rosa = f.actor(&mut e, "rosa", "restricted", &["finance"]);
    let reply = e.call(&rosa, "sources", &json!({}));
    // The ERP's invoices are bound by what changed, but the join reads them too, so they were read whole.
    let erp = line(&reply, "sx_erp");
    assert_eq!(erp["tables"][0]["by_change"], "changed_at", "{erp}");
    assert!(erp["tables"][0]["read_whole"].as_str().unwrap().contains("Match"), "{erp}");
    // The join is on both lines, naming the other, and held last time because the list couldn't be read.
    for (name, other) in [("sx_erp", "sx_lists"), ("sx_lists", "sx_erp")] {
        let tables = line(&reply, name)["tables"].as_array().unwrap().clone();
        let join = tables.iter().find(|t| t["type"] == "Match").unwrap_or_else(|| panic!("no join on {name}: {tables:?}"));
        assert_eq!(join["joined_with"], json!([other]), "{join}");
        assert_eq!(join["held"], json!({ "state": "held", "because": ["sx_lists"], "why": "failed" }), "{join}");
    }
    assert!(line(&reply, "sx_ledger")["tables"].as_array().unwrap().iter().all(|t| t["type"] != "Match"));
}

#[test]
fn who_may_not_manage_cant_read_add_or_change_a_source() {
    let f = Fixture::new();
    let mut e = f.engine();
    let olga = f.actor(&mut e, "olga", "internal", &[]);
    let ivo = f.actor(&mut e, "ivo", "restricted", &["finance"]);
    let dana = f.actor(&mut e, "dana", "internal", &[]);
    f.with_role("olga", "data", &["home", "build"]);
    f.with_role("ivo", "finance", &["home", "decisions", "explore"]);
    f.with_role("dana", "clerk", &["home", "decisions"]);
    let worker = f.no_worker();
    let source = json!({ "name": "sx_erp", "connector": "postgres" });
    for who in [&olga, &ivo, &dana] {
        let read = e.call(who, "sources", &json!({}));
        assert_eq!(read["error"], "not_a_data_manager", "{}: {read}", who.id);
        says_nothing_secret("a refusal", &read.to_string());
        let checked = manager::check_source(&mut e, who, &worker, &source);
        assert_eq!(checked["error"], "not_a_data_manager", "{}: {checked}", who.id);
        let added = manager::start_onboarding(&mut e, who, &worker, &json!({ "grow": "Also read the price list.", "sources": [{ "name": "sx_prices", "connector": "postgres" }] }));
        assert_eq!(added["error"], "not_a_data_manager", "{}: {added}", who.id);
        let scheduled = manager::set_schedule(&mut e, who, &json!({ "source": "sx_erp", "every_minutes": 15 }));
        assert_eq!(scheduled["error"], "not_a_data_manager", "{}: {scheduled}", who.id);
        // Nor can they give, replace or sign in for a login.
        let login = json!({ "name": "sx_vault", "connector": "postgres", "login": { "host": "vault.internal", "database": "ledger", "user": "lena", "password": "sealedhunter9" } });
        let given = logins::give(&mut e, who, &worker, &login);
        assert_eq!(given["error"], "not_a_data_manager", "{}: {given}", who.id);
        says_nothing_secret("a refused login", &given.to_string());
        let signing = signing_in::start(&mut e, who, &json!({ "name": "sx_crm", "connector": "salesforce", "origin": "https://sepia.example" }));
        assert_eq!(signing["error"], "not_a_data_manager", "{}: {signing}", who.id);
        let seen = manager::columns_seen(&mut e, who, &json!({ "source": "sx_erp" }));
        assert_eq!(seen["error"], "not_a_data_manager", "{}: {seen}", who.id);
    }
    // Nothing was kept or changed, and each refusal is on the record.
    let checks: i64 = f.client().query_one("SELECT count(*) FROM sepia.source_checks", &[]).unwrap().get(0);
    assert_eq!(checks, 0);
    let schedules: Value = f.client().query_one("SELECT value FROM sepia.settings WHERE key = 'source_schedules'", &[]).unwrap().get(0);
    assert_eq!(schedules, json!({ "sx_lists": 1440 }));
    let changes: i64 = f.client().query_one("SELECT count(*) FROM sepia.onboardings", &[]).unwrap().get(0);
    assert_eq!(changes, 0);
    let logins: i64 = f.client().query_one("SELECT (SELECT count(*) FROM sepia.source_logins) + (SELECT count(*) FROM sepia.source_sign_ins)", &[]).unwrap().get(0);
    assert_eq!(logins, 0, "no login was kept and no sign-in started");
    says_nothing_secret("the store", &f.kept());
    for tool in ["sources", "manager.source.check", "manager.onboarding.start", "manager.source.schedule", "manager.source.login", "manager.source.sign_in", "manager.source.columns_seen"] {
        let refused: i64 = f.client().query_one("SELECT count(*) FROM sepia.audit WHERE tool = $1 AND outcome <> 'ok'", &[&tool]).unwrap().get(0);
        assert_eq!(refused, 3, "{tool} is on the record for each of them");
    }
}

#[test]
fn a_source_says_how_its_columns_changed_until_somebody_has_seen_it() {
    let f = Fixture::new();
    let mut e = f.engine();
    let rosa = f.actor(&mut e, "rosa", "restricted", &["finance"]);
    f.with_role("rosa", "owner", &["home", "build"]);
    f.client()
        .batch_execute(
            r#"INSERT INTO sepia.sync_cursors (source, entity, track, schema_columns, schema_drift, drift_at) VALUES
               ('sx_erp', 'public.invoices', 'changed_at', '[["id", "VARCHAR"], ["note", "VARCHAR"]]', '[{"change": "removed", "column": "note", "was": "VARCHAR"}, {"change": "added", "column": "region", "now": "VARCHAR"}]', now()),
               ('sx_lists', 'public.entries', '', '[["id", "VARCHAR"]]', '[{"change": "added", "column": "kind", "now": "VARCHAR"}]', now())"#,
        )
        .unwrap();
    let before = e.call(&rosa, "sources", &json!({}));
    assert_eq!(line(&before, "sx_erp")["changed"][0]["changes"].as_array().unwrap().len(), 2, "{before}");
    assert_eq!(line(&before, "sx_ledger")["changed"], json!([]));
    assert_eq!(manager::columns_seen(&mut e, &rosa, &json!({ "source": "sx_erp" }))["tables"], 1);
    let after = e.call(&rosa, "sources", &json!({}));
    assert_eq!(line(&after, "sx_erp")["changed"], json!([]), "{after}");
    assert_eq!(line(&after, "sx_lists")["changed"].as_array().unwrap().len(), 1, "another source's stays");
    let columns: Value = f.client().query_one("SELECT schema_columns FROM sepia.sync_cursors WHERE source = 'sx_erp'", &[]).unwrap().get(0);
    assert_eq!(columns, json!([["id", "VARCHAR"], ["region", "VARCHAR"]]));
}

#[test]
fn a_check_says_what_to_set_and_never_keeps_or_says_the_login() {
    let f = Fixture::new();
    let mut e = f.engine();
    let rosa = f.actor(&mut e, "rosa", "restricted", &["finance"]);
    let worker = f.no_worker();

    // No login set: it says which variable to set, and doesn't ask the worker.
    let missing = manager::check_source(&mut e, &rosa, &worker, &json!({ "name": "sx_ledger", "connector": "postgres" }));
    assert_eq!(missing["ok"], false, "{missing}");
    assert_eq!(missing["code"], "login_missing", "{missing}");
    assert_eq!(missing["env"], "SEPIA_SOURCE_SX_LEDGER_DSN");
    assert!(missing["fix"].as_str().unwrap().contains("SEPIA_SOURCE_SX_LEDGER_DSN"), "{missing}");

    // A login set, and a check that can't run: it says so in Sepia's words, and the login isn't in them.
    let failed = manager::check_source(&mut e, &rosa, &worker, &json!({ "name": "sx_erp", "connector": "postgres" }));
    assert_eq!(failed["ok"], false, "{failed}");
    assert_eq!(failed["code"], "check_failed", "{failed}");
    assert_eq!(failed["login_set"], true);
    says_nothing_secret("a check", &failed.to_string());

    // Each check is kept, and shows on its source's line.
    let reply = e.call(&rosa, "sources", &json!({}));
    assert_eq!(line(&reply, "sx_erp")["check"]["code"], "check_failed", "{reply}");
    assert_eq!(line(&reply, "sx_ledger")["check"]["code"], "login_missing", "{reply}");

    // A rest source says what to read in a profile it writes, checked part by part before anything runs.
    let headers = manager::check_source(
        &mut e,
        &rosa,
        &worker,
        &json!({ "name": "sx_portal", "connector": "rest", "entities": "entities:\n  m:\n    path: /m\n    headers: { Authorization: Bearer hunter2pass }\n    fields: { id: string }\n" }),
    );
    assert_eq!(headers["error"], "bad_entities", "{headers}");
    says_nothing_secret("a refused profile", &headers.to_string());
    let elsewhere = manager::check_source(&mut e, &rosa, &worker, &json!({ "name": "sx_portal", "connector": "rest", "entities": "entities:\n  m:\n    path: https://db.internal/m\n    fields: { id: string }\n" }));
    assert_eq!(elsewhere["error"], "bad_entities", "{elsewhere}");
    let unknown = manager::check_source(&mut e, &rosa, &worker, &json!({ "name": "sx_portal", "connector": "mail" }));
    assert_eq!(unknown["error"], "bad_connector", "mail isn't a source: {unknown}");

    // Adding a source whose login isn't set doesn't start a change: it says which variable to set.
    let added = manager::start_onboarding(&mut e, &rosa, &worker, &json!({ "grow": "Also read the price list.", "sources": [{ "name": "sx_prices", "connector": "postgres" }] }));
    assert_eq!(added["error"], "login_missing", "{added}");
    assert!(added["fix"].as_str().unwrap().contains("SEPIA_SOURCE_SX_PRICES_DSN"), "{added}");

    // What the store keeps of the checks, and the record of every step, hold no login.
    says_nothing_secret("the store", &f.kept());
    let logged: i64 = f.client().query_one("SELECT count(*) FROM sepia.audit WHERE actor_id = 'rosa' AND tool = 'manager.source.check'", &[]).unwrap().get(0);
    assert_eq!(logged, 5, "every check is on the record, refused or not");
}

#[test]
fn a_source_being_added_shows_with_its_change() {
    let f = Fixture::new();
    let mut e = f.engine();
    let rosa = f.actor(&mut e, "rosa", "restricted", &["finance"]);
    let seed = json!({ "kind": "grow", "added_sources": [{ "name": "sx_portal", "connector": "rest" }] });
    f.client()
        .execute("INSERT INTO sepia.onboardings (name, goal, levels, sources, state, seed) VALUES ('portal', 'Read the portal.', '{public,internal,confidential,restricted}', '[]', 'profiled', $1)", &[&seed])
        .unwrap();
    // One that's published is live by now, and one abandoned isn't coming.
    for (name, state) in [("old", "published"), ("dropped", "abandoned")] {
        let seed = json!({ "kind": "grow", "added_sources": [{ "name": format!("sx_{name}"), "connector": "postgres" }] });
        f.client().execute("INSERT INTO sepia.onboardings (name, goal, levels, sources, state, seed) VALUES ($1, 'x', '{public}', '[]', $2, $3)", &[&name, &state, &seed]).unwrap();
    }
    let reply = e.call(&rosa, "sources", &json!({}));
    let adding = reply["adding"].as_array().unwrap();
    assert_eq!(adding.len(), 1, "{reply}");
    assert_eq!(adding[0]["name"], "sx_portal");
    assert_eq!(adding[0]["change"], "portal");
    assert_eq!(adding[0]["change_state"], "profiled");
    assert_eq!(adding[0]["login"]["env"], "SEPIA_SOURCE_SX_PORTAL_DSN");
}

#[test]
fn a_sealed_login_is_used_but_never_comes_back() {
    let f = Fixture::new();
    let mut e = f.engine();
    let rosa = f.actor(&mut e, "rosa", "restricted", &["finance"]);
    let worker = f.no_worker();
    f.seal("sx_ledger", "postgres", SEALED_LOGIN);

    // The ledger has no variable, but a sealed login: its line says so, and only that.
    let reply = e.call(&rosa, "sources", &json!({}));
    let ledger = line(&reply, "sx_ledger");
    assert_eq!(ledger["login"], json!({ "env": "SEPIA_SOURCE_SX_LEDGER_DSN", "set": true, "sealed": true, "from": "sealed", "how": "typed" }), "{ledger}");
    assert_ne!(ledger["state"], "no_login", "{ledger}");
    assert_eq!(reply["connect"]["sealing"], true, "{reply}");
    says_nothing_secret("the sources' lines", &reply.to_string());

    // A check goes on to the worker with it, and what comes back doesn't hold it.
    let checked = manager::check_source(&mut e, &rosa, &worker, &json!({ "name": "sx_ledger", "connector": "postgres" }));
    assert_eq!(checked["code"], "check_failed", "the worker isn't here, so it's asked and fails: {checked}");
    assert_eq!(checked["login_set"], true, "{checked}");
    says_nothing_secret("a check", &checked.to_string());

    // No tool gives it back, whatever it's asked.
    let definitions = tools::definitions();
    for tool in definitions.as_array().unwrap() {
        let name = tool["name"].as_str().unwrap();
        for args in [json!({}), json!({ "source": "sx_ledger", "name": "sx_ledger" })] {
            says_nothing_secret(&format!("the tool {name}"), &e.call(&rosa, name, &args).to_string());
        }
    }

    // A login typed for another source is checked first: the worker isn't here, so it isn't kept, and the refusal
    // doesn't quote it. Nor does a key Sepia won't take.
    let typed = json!({ "name": "sx_vault", "connector": "postgres", "login": { "host": "vault.internal:5432", "database": "ledger", "user": "lena", "password": "sealedhunter9" } });
    let given = logins::give(&mut e, &rosa, &worker, &typed);
    assert_eq!(given["ok"], false, "{given}");
    assert!(given.get("sealed").is_none(), "{given}");
    assert_eq!(f.sealed_rows("sx_vault"), 0, "a login that wasn't checked isn't kept");
    says_nothing_secret("a login that failed its check", &given.to_string());
    let live = logins::give(&mut e, &rosa, &worker, &json!({ "name": "sx_cards", "connector": "stripe", "login": { "key": "sk_live_sealedhunter9" } }));
    assert_eq!(live["error"], "needs_test_key", "{live}");
    says_nothing_secret("a refused key", &live.to_string());

    // The store holds it only sealed, and the record of every step names the source and never the login.
    let sealed: Vec<u8> = f.client().query_one("SELECT sealed FROM sepia.source_logins WHERE source = 'sx_ledger'", &[]).unwrap().get(0);
    assert!(!String::from_utf8_lossy(&sealed).contains("sealedhunter9"), "the login is kept sealed");
    says_nothing_secret("the store", &f.kept());
    let recorded: i64 = f.client().query_one("SELECT count(*) FROM sepia.audit WHERE actor_id = 'rosa' AND tool = 'manager.source.login'", &[]).unwrap().get(0);
    assert_eq!(recorded, 2, "each login given is on the record");
}

#[test]
fn the_variable_wins_over_a_sealed_login() {
    let f = Fixture::new();
    let mut e = f.engine();
    let rosa = f.actor(&mut e, "rosa", "restricted", &["finance"]);
    let worker = f.no_worker();
    f.seal("sx_erp", "postgres", SEALED_LOGIN);

    // The ERP's variable is set, so its line says the login comes from there, though one is sealed too.
    let reply = e.call(&rosa, "sources", &json!({}));
    assert_eq!(line(&reply, "sx_erp")["login"], json!({ "env": "SEPIA_SOURCE_SX_ERP_DSN", "set": true, "sealed": true, "from": "env", "how": "typed" }), "{reply}");

    // A login can't be given or signed in for here while the variable is set: it says which variable wins.
    let typed = json!({ "name": "sx_erp", "connector": "postgres", "login": { "host": "vault.internal", "database": "ledger", "user": "lena", "password": "sealedhunter9" } });
    let given = logins::give(&mut e, &rosa, &worker, &typed);
    assert_eq!(given["error"], "variable_set", "{given}");
    assert!(given["fix"].as_str().unwrap().contains("SEPIA_SOURCE_SX_ERP_DSN"), "{given}");
    let signing = signing_in::start(&mut e, &rosa, &json!({ "name": "sx_erp", "connector": "salesforce", "origin": "https://sepia.example" }));
    assert_eq!(signing["error"], "variable_set", "{signing}");
    says_nothing_secret("a refusal", &format!("{given} {signing}"));

    // What was sealed is as it was.
    let by: String = f.client().query_one("SELECT given_by FROM sepia.source_logins WHERE source = 'sx_erp'", &[]).unwrap().get(0);
    assert_eq!(by, "test");
}

#[test]
fn the_connector_registry_is_read_through_the_guard_and_on_the_record() {
    let f = Fixture::new();
    let mut e = f.engine();
    let rosa = f.actor(&mut e, "rosa", "restricted", &["finance"]);
    let dana = f.actor(&mut e, "dana", "internal", &[]);
    f.with_role("dana", "clerk", &["home", "decisions"]);

    let registry = e.call(&rosa, "connectors", &json!({}));
    assert_eq!(registry["verbs"], json!(["discover", "read_changes", "stream", "watch", "write", "probe", "provision"]), "{registry}");
    let systems = registry["systems"].as_array().unwrap();
    let sftp = systems.iter().find(|s| s["id"] == "sftp").expect("SFTP is on the board");
    assert_eq!((&sftp["connector"], &sftp["preset"], &sftp["app"], &sftp["meets"]), (&json!("lake"), &json!("sftp"), &json!("drive"), &json!(["blob_store"])), "{sftp}");
    assert!(sftp["login"]["fields"].as_array().unwrap().iter().any(|f| f[0] == "host_key"), "{sftp}");
    // A system coming soon has no connector or login; every live one names a connector the registry has.
    let names: Vec<&str> = registry["connectors"].as_array().unwrap().iter().filter_map(|c| c["name"].as_str()).collect();
    for system in systems {
        assert_eq!(system["live"], system["connector"].is_string(), "{system}");
        if let Some(connector) = system["connector"].as_str() {
            assert!(names.contains(&connector), "{system}");
        } else {
            assert!(system["login"].is_null(), "{system}");
        }
    }
    let lake = registry["connectors"].as_array().unwrap().iter().find(|c| c["name"] == "lake").unwrap();
    assert_eq!(lake["verbs"], json!(["discover", "read_changes", "stream", "write", "probe"]));
    // The sources answer carries the same board, for Connect.
    assert_eq!(e.call(&rosa, "sources", &json!({}))["systems"], registry["systems"]);
    // Nothing in it is secret, so anyone signed in may read it; and every read is on the record.
    assert_eq!(e.call(&dana, "connectors", &json!({}))["systems"], registry["systems"]);
    let read: i64 = f.client().query_one("SELECT count(*) FROM sepia.audit WHERE tool = 'connectors' AND outcome = 'ok'", &[]).unwrap().get(0);
    assert_eq!(read, 2, "each read of the registry is on the record");
}

#[test]
fn a_private_host_is_pinned_per_source_by_a_manager_and_on_the_record() {
    let f = Fixture::new();
    let mut e = f.engine();
    let rosa = f.actor(&mut e, "rosa", "restricted", &["finance"]);
    let olga = f.actor(&mut e, "olga", "internal", &[]);
    let dana = f.actor(&mut e, "dana", "internal", &[]);
    f.with_role("olga", "data", &["home", "build"]);
    f.with_role("dana", "clerk", &["home", "decisions"]);
    let pin = json!({ "name": "sx_erp", "host": "100.64.0.7", "port": 2222 });
    let pins = |f: &Fixture| -> i64 { f.client().query_one("SELECT count(*) FROM sepia.private_peers", &[]).unwrap().get(0) };

    // Whoever may not manage sources can't pin, or unpin.
    for who in [&olga, &dana] {
        assert_eq!(peers::pin(&mut e, who, &pin)["error"], "not_a_data_manager", "{}", who.id);
        assert_eq!(peers::pin(&mut e, who, &json!({ "name": "sx_erp", "host": null }))["error"], "not_a_data_manager", "{}", who.id);
    }
    assert_eq!(pins(&f), 0);

    // Only a private address, never a metadata service, this machine or the internet.
    for (host, port, code) in [
        ("169.254.169.254", 80, "not_pinnable"),
        ("metadata.google.internal", 80, "not_pinnable"),
        ("127.0.0.1", 22, "not_pinnable"),
        ("8.8.8.8", 22, "not_pinnable"),
        ("100.64.0.7", 0, "bad_port"),
        ("", 22, "bad_host"),
    ] {
        let refused = peers::pin(&mut e, &rosa, &json!({ "name": "sx_erp", "host": host, "port": port }));
        assert_eq!(refused["error"], code, "{host}: {refused}");
        assert!(refused["fix"].is_string(), "{refused}");
    }
    assert_eq!(peers::pin(&mut e, &rosa, &json!({ "name": "../x", "host": "100.64.0.7", "port": 22 }))["error"], "bad_source");
    assert_eq!(pins(&f), 0);

    // Pinned for one source: its line says so, and only that source may reach exactly that host and port.
    let pinned = peers::pin(&mut e, &rosa, &pin);
    assert_eq!((pinned["ok"].clone(), pinned["peer"].clone()), (json!(true), json!("100.64.0.7:2222")), "{pinned}");
    assert_eq!(line(&e.call(&rosa, "sources", &json!({})), "sx_erp")["peer"], "100.64.0.7:2222");
    assert_eq!(line(&e.call(&rosa, "sources", &json!({})), "sx_lists")["peer"], Value::Null);
    let mut client = f.client();
    assert_eq!(peers::refused_in(&mut client, "sx_erp", "100.64.0.7", 2222, true), None);
    // Another source using the pinned host is refused, as is another port, and a metadata service ever.
    for (source, host, port) in [("sx_lists", "100.64.0.7", 2222), ("sx_erp", "100.64.0.7", 22), ("sx_erp", "10.0.0.5", 2222), ("sx_erp", "169.254.169.254", 80)] {
        let why = peers::refused_in(&mut client, source, host, port, true);
        assert!(why.as_deref().is_some_and(|w| !w.contains(host)), "{source} at {host}:{port}: {why:?}");
    }
    // Outside production a developer's own network is reached as it always was, but never a metadata service.
    assert_eq!(peers::refused_in(&mut client, "sx_lists", "100.64.0.7", 2222, false), None);
    assert!(peers::refused_in(&mut client, "sx_lists", "169.254.169.254", 80, false).is_some());

    // Taken away, the source is refused again in production.
    let unpinned = peers::pin(&mut e, &rosa, &json!({ "name": "sx_erp", "host": null }));
    assert_eq!(unpinned["peer"], Value::Null, "{unpinned}");
    assert!(peers::refused_in(&mut client, "sx_erp", "100.64.0.7", 2222, true).is_some());

    // Every pin, refusal and unpin is on the record, with who asked.
    let on_record = |tool: &str, outcome: &str| -> i64 {
        f.client().query_one("SELECT count(*) FROM sepia.audit WHERE tool = $1 AND outcome = $2", &[&tool, &outcome]).unwrap().get(0)
    };
    assert_eq!(on_record("manager.source.pin", "ok"), 8, "rosa's pin and each pin she was refused for what it named");
    assert_eq!(on_record("manager.source.pin", "refused"), 2, "olga's and dana's refusals");
    assert_eq!(on_record("manager.source.unpin", "refused"), 2);
    assert_eq!(on_record("manager.source.unpin", "ok"), 1);
}

/// The spreadsheets brought in are listed with what each made, and only for whoever looks after the data.
#[test]
fn guard_imported_files_are_listed_only_for_whoever_looks_after_the_data() {
    let f = Fixture::new();
    let mut e = f.engine();
    let rosa = f.actor(&mut e, "rosa", "restricted", &["finance"]);
    let dana = f.actor(&mut e, "dana", "internal", &[]);
    f.client()
        .batch_execute(
            "INSERT INTO sepia.runs (object_type, object_id, action, model_version, actor_id, run_key, params, reason, writer_level, writer_compartments, approvals_needed, state, imported)
             SELECT 'Invoice', 'X' || n, 'create', 'v', 'rosa', 'k' || n, '{}', 'Imported', 3, '{}', 0, CASE WHEN n = 3 THEN 'not_done' ELSE 'done' END, 'march.csv' FROM generate_series(1, 3) n",
        )
        .unwrap();
    let reply = e.call(&rosa, "sources", &json!({}));
    let imports = reply["imports"].as_array().unwrap();
    assert_eq!(imports.len(), 1, "{reply}");
    assert_eq!((imports[0]["file"].as_str(), imports[0]["type"].as_str(), imports[0]["records"].as_i64()), (Some("march.csv"), Some("Invoice"), Some(2)), "{reply}");
    assert!(imports[0]["at"].is_string());
    let refused = e.call(&dana, "sources", &json!({}));
    assert!(refused.get("error").is_some() && !refused.to_string().contains("march.csv"), "{refused}");
}
