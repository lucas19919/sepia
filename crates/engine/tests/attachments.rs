//! Attachments on any record, on AdventureWorks, where a supplier is read at internal with the
//! procurement compartment, and Shaky Frames is raised to confidential:
//! - A file put on a record takes the record's level and its type's compartments, whoever puts it there.
//! - Someone below the record, or without its compartment, gets nothing: its listing and its bytes are refused exactly
//!   as a record or file that isn't there is, and the file's text isn't found by a search, nor counted.
//! - Raising the record afterwards hides its files at once.
//! - A file's bytes never go on the audit log, and a model working for a person can't put a file anywhere.
//! - Filing is set only by whoever may manage, and nothing is queued where no file store is connected.

use crate::store;
use postgres::{Client, NoTls};
use sepia_engine::{Actor, Engine, actors};
use sepia_ontology::{Compiled, compile_full, read_dir};
use serde_json::{Value, json};
use std::path::Path;

const DATA: &str = r#"
INSERT INTO sepia.model_versions (version, language, model) VALUES ('{version}', '0.1', '{}');
INSERT INTO sepia.syncs (version) VALUES ('{version}');
INSERT INTO objects."Supplier" (_id, _source, _level, _first_sync, _last_change, name, account_number, preferred, active, credit_rating) VALUES
    ('erp:1492', 'erp', 1, 1, 1, 'Bike Parts Co', 'BIKEPA0001', true, true, 1),
    ('erp:1600', 'erp', 2, 1, 1, 'Shaky Frames', 'SHAKYF0001', false, true, 5);
"#;

const OPEN: &str = "Bike Parts Co's delivery terms: helmets ship within ten days. Reference BRIEF-0451.";
const SECRET: &str = "Shaky Frames is close to insolvency. Reference WATCH-9913.";

struct Fixture {
    compiled: Compiled,
    name: String,
    dsn: String,
}

impl Fixture {
    fn new() -> Self {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples/adventureworks");
        let compiled = compile_full(&read_dir(&dir).unwrap()).unwrap_or_else(|o| panic!("AdventureWorks doesn't compile: {:#?}", o.errors));
        let (name, dsn) = store::seeded("attachments", &compiled.ontology, &DATA.replace("{version}", &compiled.version));
        Self { compiled, name, dsn }
    }

    fn client(&self) -> Client {
        Client::connect(&self.dsn, NoTls).unwrap()
    }

    fn engine(&self) -> Engine<'_> {
        Engine::open(&self.compiled, &self.dsn).unwrap()
    }

    fn actor(&self, e: &mut Engine<'_>, id: &str, level: &str, compartments: &[&str]) -> Actor {
        let comps: Vec<String> = compartments.iter().map(|c| c.to_string()).collect();
        let token = actors::add(&mut self.client(), &self.compiled.ontology, id, "person", level, &comps, None).unwrap();
        e.authenticate(&token).unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        store::drop(&self.name);
    }
}

fn base64(bytes: &[u8]) -> String {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

fn attach(e: &mut Engine<'_>, who: &Actor, object: &str, name: &str, text: &str) -> Value {
    e.call(who, "attach", &json!({ "object": object, "name": name, "mime_type": "text/plain", "content_base64": base64(text.as_bytes()) }))
}

#[test]
fn a_file_takes_its_records_level_and_nobody_below_it_gets_a_trace() {
    let f = Fixture::new();
    let mut e = f.engine();
    let lead = f.actor(&mut e, "marta", "confidential", &["procurement", "finance"]);
    let buyer = f.actor(&mut e, "ben", "internal", &["procurement"]);
    let outsider = f.actor(&mut e, "sam", "internal", &[]);

    // Marta, at confidential, puts a file on each supplier. Each takes its supplier's level, not hers.
    let open = attach(&mut e, &lead, "Supplier/erp:1492", "terms.txt", OPEN);
    assert!(open.get("error").is_none(), "{open}");
    assert_eq!(open["level"], "internal", "{open}");
    let secret = attach(&mut e, &lead, "Supplier/erp:1600", "../../watch.txt", SECRET);
    assert_eq!(secret["level"], "confidential", "{secret}");
    assert_eq!(secret["filename"], "watch.txt", "a name never reaches another folder: {secret}");
    let compartments: Vec<String> = f.client().query_one("SELECT compartments FROM sepia.documents WHERE id = $1", &[&open["id"].as_str().unwrap()]).unwrap().get(0);
    assert_eq!(compartments, ["procurement"], "the file takes its type's compartments");
    // A confidential note on the internal supplier, kept above it, is never counted for Ben.
    let above = e.call(&lead, "ingest_document", &json!({ "source": "upload", "filename": "rating.txt", "level": "confidential", "links": [{ "object": "Supplier/erp:1492" }], "chunks": [{ "text": "Rating memo WATCH-9913." }] }));
    assert!(above.get("error").is_none(), "{above}");

    // Ben lists and opens the internal supplier's file, and reads its text.
    let listed = e.call(&buyer, "attachments", &json!({ "object": "Supplier/erp:1492" }));
    assert_eq!(listed["total"], 1, "{listed}");
    assert_eq!(listed["files"][0]["filename"], "terms.txt");
    assert_eq!(listed["files"][0]["file"], true);
    let got = e.call(&buyer, "attachment_file", &json!({ "object": "Supplier/erp:1492", "document": open["document"] }));
    assert_eq!(got["content_base64"], base64(OPEN.as_bytes()), "{got}");
    let found = e.call(&buyer, "search_documents", &json!({ "query": "BRIEF-0451" }));
    assert_eq!(found["total"], 1, "{found}");

    // Shaky Frames' file is nothing to Ben: refused as a record and a file that aren't there are, word for word.
    let hidden = e.call(&buyer, "attachments", &json!({ "object": "Supplier/erp:1600" }));
    let missing = e.call(&buyer, "attachments", &json!({ "object": "Supplier/erp:9999" }));
    assert_eq!(hidden["error"], "not_found", "{hidden}");
    assert_eq!(hidden, missing);
    let hidden_file = e.call(&buyer, "attachment_file", &json!({ "object": "Supplier/erp:1600", "document": secret["document"] }));
    let missing_file = e.call(&buyer, "attachment_file", &json!({ "object": "Supplier/erp:1600", "document": "Document/attachment:nothing" }));
    assert_eq!(hidden_file["error"], "not_found", "{hidden_file}");
    assert_eq!(hidden_file, missing_file);
    // Nor through a record he may read, which it isn't on.
    let sideways = e.call(&buyer, "attachment_file", &json!({ "object": "Supplier/erp:1492", "document": secret["document"] }));
    assert_eq!(sideways, e.call(&buyer, "attachment_file", &json!({ "object": "Supplier/erp:1492", "document": "Document/attachment:nothing" })));
    for (tool, args) in [
        ("search_documents", json!({ "query": "WATCH-9913" })),
        ("search_documents", json!({ "query": "insolvency" })),
        ("documents", json!({})),
        ("read_document", json!({ "id": secret["document"] })),
    ] {
        let said = e.call(&buyer, tool, &args).to_string();
        for never in ["insolvency", "WATCH-9913", "watch.txt", "rating.txt"] {
            assert!(!said.contains(never), "{tool} showed {never}: {said}");
        }
    }
    let all = e.call(&buyer, "documents", &json!({}));
    assert_eq!(all["total"], 1, "only his file is counted: {all}");

    // Sam lacks procurement, so neither supplier's files are his.
    for object in ["Supplier/erp:1492", "Supplier/erp:1600"] {
        assert_eq!(e.call(&outsider, "attachments", &json!({ "object": object }))["error"], "not_found");
    }
    assert_eq!(e.call(&outsider, "attachment_file", &json!({ "object": "Supplier/erp:1492", "document": open["document"] }))["error"], "not_found");
    assert_eq!(e.call(&outsider, "search_documents", &json!({ "query": "BRIEF-0451" }))["total"], 0);

    // Ben can't put a file on a record he can't read, and nothing is kept when he tries.
    let before: i64 = f.client().query_one("SELECT count(*) FROM sepia.documents", &[]).unwrap().get(0);
    let refused = attach(&mut e, &buyer, "Supplier/erp:1600", "x.txt", "planted");
    assert_eq!(refused["error"], "not_found", "{refused}");
    let after: i64 = f.client().query_one("SELECT count(*) FROM sepia.documents", &[]).unwrap().get(0);
    assert_eq!(before, after);

    // Raising Bike Parts Co hides its file from Ben at once.
    f.client().execute(r#"UPDATE objects."Supplier" SET _level = 2 WHERE _id = 'erp:1492'"#, &[]).unwrap();
    assert_eq!(e.call(&buyer, "attachments", &json!({ "object": "Supplier/erp:1492" }))["error"], "not_found");
    assert_eq!(e.call(&buyer, "attachment_file", &json!({ "object": "Supplier/erp:1492", "document": open["document"] }))["error"], "not_found");
    assert_eq!(e.call(&buyer, "search_documents", &json!({ "query": "BRIEF-0451" }))["total"], 0);
    assert_eq!(e.call(&lead, "attachments", &json!({ "object": "Supplier/erp:1492" }))["total"], 2);

    // Every call is on the audit log, and no file's bytes are.
    let mut client = f.client();
    let logged: i64 = client.query_one("SELECT count(*) FROM sepia.audit WHERE tool IN ('attach', 'attachments', 'attachment_file')", &[]).unwrap().get(0);
    assert!(logged >= 12, "{logged}");
    let audit: String = client.query_one("SELECT string_agg(args::text, ' ') FROM sepia.audit WHERE tool = 'attach'", &[]).unwrap().get(0);
    assert!(!audit.contains(&base64(OPEN.as_bytes())) && !audit.contains(&base64(SECRET.as_bytes())), "{audit}");
    assert!(audit.contains("characters of a file"), "{audit}");
}

#[test]
fn a_model_puts_no_file_anywhere_and_only_a_manager_sets_filing() {
    let f = Fixture::new();
    let mut e = f.engine();
    let all: Vec<&str> = f.compiled.ontology.compartments.iter().map(String::as_str).collect();
    let top = f.compiled.ontology.levels.last().unwrap().clone();
    let admin = f.actor(&mut e, "ada", &top, &all);
    let buyer = f.actor(&mut e, "ben", "internal", &["procurement"]);
    let mut copilot = buyer.clone();
    copilot.via = Some("copilot".to_string());

    assert_eq!(attach(&mut e, &copilot, "Supplier/erp:1492", "x.txt", "hello")["error"], "reads_only");
    let refused = attach(&mut e, &buyer, "Supplier/erp:1492", "empty.txt", "");
    assert_eq!(refused["error"], "missing_argument", "an empty file has nothing to keep: {refused}");

    // Only whoever may manage sets where documents are filed, or sees how filing stands.
    assert_eq!(e.call(&buyer, "set_filing", &json!({ "folder": "Suppliers/{title}" }))["error"], "not_a_manager");
    assert_eq!(e.call(&buyer, "filings", &json!({}))["error"], "not_a_manager");
    assert_eq!(e.call(&admin, "set_filing", &json!({ "folder": "Suppliers/../x" }))["error"], "bad_pattern");
    let set = e.call(&admin, "set_filing", &json!({ "folder": "Suppliers/{title}", "types": { "Supplier": "Vendors/{title}" } }));
    assert_eq!(set["types"]["Supplier"], "Vendors/{title}", "{set}");

    // AdventureWorks connects no file store, so a file is kept in Sepia and nothing is queued.
    let kept = attach(&mut e, &buyer, "Supplier/erp:1492", "terms.txt", OPEN);
    assert!(kept["filing"].is_null(), "{kept}");
    let filings = e.call(&admin, "filings", &json!({}));
    assert!(filings["store"].is_null(), "{filings}");
    assert_eq!(filings["filings"], json!([]));
}
