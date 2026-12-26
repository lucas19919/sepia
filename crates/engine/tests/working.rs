//! What Sepia is working on in the background: `working` lists the jobs the reader may see, and what ended a
//! few minutes ago, through `Engine::call` and the guard. Against real Postgres, with the runs the manager keeps written
//! by hand: the worker isn't here. Needs `docker compose up` in `deploy/`.
//!
//! Rosa is cleared for everything, and with no role her rail shows Build, so the data and the model are her job. Olga
//! has Build but is at internal. Dana is at internal with no Build. Two changes are being drafted: `grow_1`, which has
//! no parts yet, and `vault_1`, whose one part, a type at restricted, Olga can't read. A sync is going too.

use crate::store;
use postgres::{Client, NoTls};
use sepia_engine::{Actor, Engine, actors};
use sepia_ontology::{Compiled, Inputs, compile_full};
use serde_json::{Value, json};

const MODEL: &str = r#"
language: "0.1"
levels: [public, internal, confidential, restricted]
object_types:
  Lead:
    meaning: "Someone who might buy."
    title: name
    properties:
      name: { type: string, required: true, meaning: "Their name." }
    security:
      read: { level: internal }
  Secret:
    meaning: "Something only a few may know."
    title: name
    properties:
      name: { type: string, required: true, meaning: "What it's called." }
    security:
      read: { level: restricted }
"#;

/// `vault_1` adds a type only someone at restricted may read.
const VAULT: &str = r#"
  Vault:
    meaning: "What's kept in the vault."
    title: name
    properties:
      name: { type: string, required: true, meaning: "What it's called." }
    security:
      read: { level: restricted }
"#;

const DATA: &str = r#"
INSERT INTO sepia.model_versions (version, language, model) VALUES ('{version}', '0.1', '{}');
INSERT INTO sepia.syncs (version) VALUES ('{version}');
INSERT INTO sepia.ai_endpoints (name, url, model, runs, highest_level) VALUES ('drafter', 'http://localhost:1/v1', 'drafting-model-7', 'inside', 'restricted');
INSERT INTO sepia.ai_jobs (job, endpoint) VALUES ('modelling', 'drafter');
INSERT INTO sepia.onboardings (name, goal, levels, sources, state, seed, started_by) VALUES
  ('grow_1', 'Track leads', '{public,internal,confidential,restricted}', '[]', 'drafting', '{"kind": "grow", "wanted": "Track leads"}', 'rosa'),
  ('vault_1', 'Keep the vault', '{public,internal,confidential,restricted}', '[]', 'drafting', '{"kind": "grow", "wanted": "Keep the vault"}', 'rosa');
"#;

/// Written for each test, since its database is copied from one kept between runs, where a few minutes ago is long ago.
const RUNS: &str = r#"
INSERT INTO sepia.pipeline_runs (kind, about, started_by, started_at) VALUES
  ('draft', 'grow_1', 'rosa', now() - interval '2 minutes'),
  ('draft', 'vault_1', 'rosa', now() - interval '1 minute'),
  ('sync', NULL, 'schedule', now() - interval '30 seconds');
INSERT INTO sepia.pipeline_runs (kind, about, started_by, started_at, finished_at, ok, result) VALUES
  ('profile', 'grow_1', 'rosa', now() - interval '5 minutes', now() - interval '3 minutes', true, '{"ok": true}'),
  ('sync', NULL, 'schedule', now() - interval '2 hours', now() - interval '2 hours', false, '{"ok": false, "errors": [{"message": "SECRET-7 at postgresql://rosa:hunter2pass@db.internal"}]}');
"#;

struct Fixture {
    compiled: Compiled,
    name: String,
    dsn: String,
}

impl Fixture {
    fn new() -> Self {
        let inputs = Inputs { ontology: MODEL.to_string(), bindings: None, connectors: Vec::new() };
        let compiled = compile_full(&inputs).unwrap_or_else(|outcome| panic!("the test model doesn't compile: {:#?}", outcome.errors));
        let (name, dsn) = store::seeded("working", &compiled.ontology, &DATA.replace("{version}", &compiled.version));
        let f = Self { compiled, name, dsn };
        f.client().batch_execute(RUNS).unwrap();
        // The vault's change holds the live model and its type above Olga.
        let vault = format!("{MODEL}{VAULT}");
        f.client().execute("UPDATE sepia.onboardings SET ontology = $1, seed = seed || jsonb_build_object('ontology', $2::text, 'bindings', '') WHERE name = 'vault_1'", &[&vault, &MODEL]).unwrap();
        f
    }

    fn client(&self) -> Client {
        Client::connect(&self.dsn, NoTls).unwrap()
    }

    fn engine(&self) -> Engine<'_> {
        Engine::open(&self.compiled, &self.dsn).unwrap()
    }

    fn actor(&self, e: &mut Engine<'_>, id: &str, level: &str) -> Actor {
        let token = actors::add(&mut self.client(), &self.compiled.ontology, id, "person", level, &[], None).unwrap();
        e.authenticate(&token).unwrap()
    }

    fn with_role(&self, person: &str, role: &str, spaces: &[&str]) {
        let spaces: Vec<String> = spaces.iter().map(|s| s.to_string()).collect();
        let mut client = self.client();
        client.execute("INSERT INTO sepia.roles (id, name, spaces) VALUES ($1, $1, $2) ON CONFLICT (id) DO NOTHING", &[&role, &spaces]).unwrap();
        client.execute("UPDATE sepia.actors SET role = $2 WHERE id = $1", &[&person, &role]).unwrap();
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        store::drop(&self.name);
    }
}

fn working(e: &mut Engine<'_>, who: &Actor) -> Value {
    let answer = e.call(who, "working", &json!({}));
    assert!(answer.get("error").is_none(), "{answer}");
    answer
}

fn kinds(answer: &Value) -> Vec<String> {
    answer["jobs"].as_array().unwrap().iter().map(|j| format!("{}:{}", j["kind"].as_str().unwrap(), j["change"].as_str().or(j["type"].as_str()).unwrap_or("-"))).collect()
}

fn base64(text: &str) -> String {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD.encode(text)
}

#[test]
fn whoever_looks_after_the_model_and_the_data_sees_the_drafts_and_the_sync_with_the_model_drafting() {
    let f = Fixture::new();
    let mut e = f.engine();
    let rosa = f.actor(&mut e, "wk_rosa", "restricted");
    let answer = working(&mut e, &rosa);
    // What's in progress first, the newest first, then what ended in the last few minutes. The sync that failed two
    // hours ago is long gone.
    assert_eq!(kinds(&answer), ["sync:-", "draft:vault_1", "draft:grow_1", "read:grow_1"], "{answer}");
    assert_eq!(answer["running"], 3);
    let draft = &answer["jobs"][2];
    assert_eq!(draft["model"], "drafting-model-7", "the AI drafting it: {draft}");
    assert_eq!(draft["title"], "Track leads", "{draft}");
    assert!(draft["started"].as_u64().unwrap() > 0 && draft["finished"].is_null(), "{draft}");
    let read = &answer["jobs"][3];
    assert_eq!((read["ok"].as_bool(), read["model"].is_null()), (Some(true), true), "reading the sources isn't a model's work: {read}");
    // Nothing the worker said, which can quote a row or a login, is in the answer.
    for secret in ["SECRET-7", "hunter2pass", "db.internal"] {
        assert!(!answer.to_string().contains(secret), "{secret} reached the answer: {answer}");
    }
    let logged: i64 = f.client().query_one("SELECT count(*) FROM sepia.audit WHERE actor_id = 'wk_rosa' AND tool = 'working' AND outcome = 'ok'", &[]).unwrap().get(0);
    assert_eq!(logged, 1, "the read is on the record");
}

#[test]
fn a_job_about_a_change_or_a_source_the_reader_cant_read_is_neither_shown_nor_counted() {
    let f = Fixture::new();
    let mut e = f.engine();
    let olga = f.actor(&mut e, "wk_olga", "internal");
    let dana = f.actor(&mut e, "wk_dana", "internal");
    f.with_role("wk_olga", "wk_builder", &["home", "build"]);
    f.with_role("wk_dana", "wk_clerk", &["home", "decisions", "explore"]);

    // Olga looks after the model, so she sees the draft with no parts yet, under the words she may read. The vault's
    // only part is above her, and the sync is for whoever may manage, since a source can hold anything.
    let hers = working(&mut e, &olga);
    assert_eq!(kinds(&hers), ["draft:grow_1", "read:grow_1"], "{hers}");
    assert_eq!(hers["running"], 1, "nothing hidden is counted: {hers}");
    assert!(!hers.to_string().contains("vault"), "{hers}");
    let withheld: Vec<String> = f.client().query_one("SELECT withheld FROM sepia.audit WHERE actor_id = 'wk_olga' AND tool = 'working'", &[]).unwrap().get(0);
    assert!(withheld.iter().any(|w| w == "change:vault_1"), "what was left out is on the record: {withheld:?}");

    // Dana doesn't look after the model or the data: nothing, and nothing counted.
    let ours = working(&mut e, &dana);
    assert_eq!((ours["jobs"].clone(), ours["running"].clone()), (json!([]), json!(0)), "{ours}");
}

#[test]
fn a_spreadsheet_is_its_own_persons_and_one_about_a_type_they_cant_read_is_not_shown() {
    let f = Fixture::new();
    let mut e = f.engine();
    let ana = f.actor(&mut e, "wk_ana", "internal");
    let bo = f.actor(&mut e, "wk_bo", "restricted");
    f.with_role("wk_ana", "wk_clerk2", &["home", "explore"]);
    let file = base64("name\nAcme\nKessler\n");

    // Ana imports into Secret, which she can't read: refused like any request for it, and never listed or counted,
    // even to her.
    let secret = e.call(&ana, "import", &json!({ "type": "Secret", "name": "secrets.csv", "content_base64": file, "dry_run": false, "key": "s-1" }));
    assert!(secret.get("error").is_some(), "{secret}");
    // She reads a file to plan it: that's hers, and it's done.
    let planned = e.call(&ana, "import", &json!({ "name": "leads.csv", "content_base64": file }));
    assert!(planned.get("error").is_none(), "{planned}");
    // Lead isn't hers to import into: her import says so, with how to fix it.
    let lead = e.call(&ana, "import", &json!({ "type": "Lead", "name": "leads.csv", "content_base64": file, "dry_run": false, "key": "l-1" }));
    assert!(lead.get("error").is_some(), "{lead}");

    let hers = working(&mut e, &ana);
    assert_eq!(kinds(&hers), ["import:Lead", "file_read:-"], "the newest first: {hers}");
    assert_eq!(hers["running"], 0);
    assert!(!hers.to_string().contains("Secret") && !hers.to_string().contains("secrets.csv"), "{hers}");
    let import = &hers["jobs"][0];
    assert_eq!((import["ok"].as_bool(), import["file"].as_str()), (Some(false), Some("leads.csv")), "{import}");
    assert_eq!(import["outcome"]["problem"]["message"], lead["message"], "it says why, as the import did: {import}");
    assert_eq!(import["progress"], json!({ "done": 0, "of": 2 }), "the file's rows: {import}");
    assert_eq!(hers["jobs"][1]["ok"], true);

    // Bo is cleared for everything, but the spreadsheets are Ana's.
    let his = working(&mut e, &bo);
    assert!(!his.to_string().contains("leads.csv"), "{his}");
}
