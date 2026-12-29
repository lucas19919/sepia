//! Semantic document engine guard & citation tests:
//! - Ingesting documents attached to ontology records inherits at least the linked record's
//!   clearance level and compartments.
//! - Searching and reading documents returns exact `Document/<id>#chunk.<n>` citations and page
//!   numbers with untrusted text wrapping, while hiding documents above the reader's clearance
//!   completely (zero trace in list, search, read, and counts).
//! - Raising a linked record's level after ingestion immediately hides any document attached to it.
//! - Read-only model actors (`via: Some(...)`) cannot ingest documents.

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

struct Fixture {
    compiled: Compiled,
    name: String,
    dsn: String,
}

impl Fixture {
    fn new() -> Self {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples/adventureworks");
        let compiled = compile_full(&read_dir(&dir).unwrap()).unwrap_or_else(|o| panic!("AdventureWorks doesn't compile: {:#?}", o.errors));
        let (name, dsn) = store::seeded("documents", &compiled.ontology, &DATA.replace("{version}", &compiled.version));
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

#[test]
fn documents_inherit_linked_clearance_and_hide_above_reader() {
    let f = Fixture::new();
    let mut e = f.engine();
    let all_comps: Vec<&str> = f.compiled.ontology.compartments.iter().map(String::as_str).collect();
    let lead = f.actor(&mut e, "marta", "confidential", &all_comps);
    let buyer = f.actor(&mut e, "ben", "internal", &["procurement"]);
    let outsider = f.actor(&mut e, "sam", "internal", &[]);

    // 1. Ingest a delivery confirmation linked to internal supplier Bike Parts Co.
    let doc1 = e.call(
        &lead,
        "ingest_document",
        &json!({
            "id": "po-4001-confirm",
            "source": "mail",
            "filename": "PO-4001-confirmation.pdf",
            "mime_type": "application/pdf",
            "page_count": 2,
            "level": "internal",
            "links": [{ "object": "Supplier/erp:1492", "role": "attachment" }],
            "chunks": [
                { "chunk_index": 0, "page": 1, "char_start": 0, "char_end": 78, "text": "Order confirmation PO-4001 from Bike Parts Co: remaining 280 helmets ship Dec 18." },
                { "chunk_index": 1, "page": 2, "char_start": 0, "char_end": 54, "text": "Payment terms net 30 days. Reference code ALPHA-7721." }
            ]
        }),
    );
    assert!(doc1.get("error").is_none(), "ingest doc1 failed: {doc1}");
    assert_eq!(doc1["chunks"], 2);

    // 2. Ingest a credit-watch memo linked to confidential supplier Shaky Frames (even though level=internal was passed!).
    let doc2 = e.call(
        &lead,
        "ingest_document",
        &json!({
            "id": "shaky-credit-memo",
            "source": "files",
            "filename": "shaky-insolvency-watch.pdf",
            "mime_type": "application/pdf",
            "page_count": 1,
            "level": "internal",
            "links": [{ "object": "Supplier/erp:1600", "role": "evidence" }],
            "chunks": [
                { "chunk_index": 0, "page": 1, "char_start": 0, "char_end": 76, "text": "CONFIDENTIAL credit watch on Shaky Frames: ALPHA-7721 insolvency warning." }
            ]
        }),
    );
    assert!(doc2.get("error").is_none(), "ingest doc2 failed: {doc2}");
    // Must have been raised automatically to confidential because Supplier/erp:1600 is at level 2.
    assert_eq!(doc2["level"], "confidential");

    // 3. Lead sees both documents in search for shared token ALPHA-7721.
    let lead_hits = e.call(&lead, "search_documents", &json!({ "query": "ALPHA-7721" }));
    assert_eq!(lead_hits["total"], 2, "lead should see both docs: {lead_hits}");

    // 4. Internal buyer (with procurement compartment) sees ONLY doc1 (with exact citation + page + untrusted text), zero trace of doc2!
    let buyer_hits = e.call(&buyer, "search_documents", &json!({ "query": "ALPHA-7721" }));
    assert_eq!(buyer_hits["total"], 1, "buyer must see only 1 hit: {buyer_hits}");
    let hit = &buyer_hits["hits"][0];
    assert_eq!(hit["citation"], "Document/po-4001-confirm#chunk.1");
    assert_eq!(hit["page"], 2);
    assert!(hit["text"]["untrusted_text"].as_str().unwrap().contains("ALPHA-7721"));

    // What a file is called comes from outside as much as what it says.
    let name = json!({ "untrusted_text": "PO-4001-confirmation.pdf" });
    let listed = e.call(&buyer, "documents", &json!({ "object": "Supplier/erp:1492" }));
    let read = e.call(&buyer, "read_document", &json!({ "id": "po-4001-confirm" }));
    for given in [hit, &listed["documents"][0], &read] {
        assert_eq!((&given["filename"], &given["title"]), (&name, &name), "{given}");
    }

    // Outsider without the `procurement` compartment sees zero hits (compartment isolation inherited from Supplier).
    let outsider_hits = e.call(&outsider, "search_documents", &json!({ "query": "ALPHA-7721" }));
    assert_eq!(outsider_hits["total"], 0, "outsider lacking procurement must see 0 hits: {outsider_hits}");

    // Buyer searching specifically for the confidential keyword gets zero hits.
    let secret_search = e.call(&buyer, "search_documents", &json!({ "query": "insolvency" }));
    assert_eq!(secret_search["total"], 0);

    // Buyer calling read_document directly on doc2 gets not_found (identical to missing doc).
    let read_hidden = e.call(&buyer, "read_document", &json!({ "id": "shaky-credit-memo" }));
    assert_eq!(read_hidden["error"], "not_found");

    // Buyer listing documents for Shaky Frames gets 0 without revealing existence.
    let list_hidden_obj = e.call(&buyer, "documents", &json!({ "object": "Supplier/erp:1600" }));
    assert_eq!(list_hidden_obj["total"], 0);

    // 5. Dynamic raise: raising Supplier/erp:1492 to level 2 immediately hides doc1 from buyer!
    f.client().execute(r#"UPDATE objects."Supplier" SET _level = 2 WHERE _id = 'erp:1492'"#, &[]).unwrap();
    let after_raise_search = e.call(&buyer, "search_documents", &json!({ "query": "ALPHA-7721" }));
    assert_eq!(after_raise_search["total"], 0, "raised object must hide linked doc: {after_raise_search}");
    let after_raise_read = e.call(&buyer, "read_document", &json!({ "id": "po-4001-confirm" }));
    assert_eq!(after_raise_read["error"], "not_found");

    // Lead still reads doc1 cleanly.
    let lead_read = e.call(&lead, "read_document", &json!({ "id": "Document/po-4001-confirm", "page": 1 }));
    assert_eq!(lead_read["chunks"].as_array().unwrap().len(), 1);
    assert_eq!(lead_read["chunks"][0]["part"], "Document/po-4001-confirm#chunk.0");

    // 6. Read-only copilot actor cannot ingest documents.
    let mut copilot = lead.clone();
    copilot.via = Some("copilot".to_string());
    let refused: Value = e.call(
        &copilot,
        "ingest_document",
        &json!({ "source": "upload", "filename": "x.txt", "chunks": [{ "text": "hello" }] }),
    );
    assert_eq!(refused["error"], "reads_only");
}

/// Keeps a document the way the lead would, on the records given, and what it mentions beside it, as the worker finds it.
fn keep(f: &Fixture, e: &mut Engine<'_>, lead: &Actor, id: &str, filename: &str, about: &[&str], mentions: &[&str]) {
    let links: Vec<Value> = about.iter().map(|o| json!({ "object": o })).collect();
    let kept = e.call(lead, "ingest_document", &json!({ "id": id, "source": "files", "filename": filename, "level": "internal", "links": links, "chunks": [{ "chunk_index": 0, "page": 1, "text": format!("What {filename} says.") }] }));
    assert!(kept.get("error").is_none(), "{kept}");
    for object in mentions {
        let (ty, record) = object.split_once('/').unwrap();
        f.client()
            .execute("INSERT INTO sepia.document_mentions (document_id, object_type, object_id, how, property, said, chunk_index, page) VALUES ($1, $2, $3, 'name', 'name', $4, 0, 1)", &[&id, &ty, &record, &format!("as {record} is called")])
            .unwrap();
    }
}

#[test]
fn a_document_is_a_record_and_what_a_reader_cant_read_is_nowhere_in_it() {
    let f = Fixture::new();
    let mut e = f.engine();
    let all: Vec<&str> = f.compiled.ontology.compartments.iter().map(String::as_str).collect();
    let marta = f.actor(&mut e, "marta", "confidential", &all);
    let ben = f.actor(&mut e, "ben", "internal", &["procurement"]);
    let sam = f.actor(&mut e, "sam", "internal", &[]);
    // Bike Parts Co is internal and Shaky Frames confidential. Ben may read the first alone, and Sam neither.
    let (parts, shaky) = ("Supplier/erp:1492", "Supplier/erp:1600");
    keep(&f, &mut e, &marta, "terms", "Terms 2026.pdf", &[parts], &[shaky]);
    keep(&f, &mut e, &marta, "watch", "Credit watch.docx", &[shaky], &[parts]);
    keep(&f, &mut e, &marta, "minutes", "Minutes.txt", &[], &[parts, shaky]);

    // It's listed, counted, spread, found and filtered like any record, and only as far as the reader may read.
    let listed = |e: &mut Engine<'_>, who: &Actor, args: Value| -> (Vec<String>, i64) {
        let mut asked = args;
        asked["type"] = json!("Document");
        let out = e.call(who, "query", &asked);
        let mut ids: Vec<String> = out["records"].as_array().unwrap_or_else(|| panic!("{out}")).iter().map(|r| r["object"].as_str().unwrap().replace("Document/", "")).collect();
        ids.sort();
        (ids, out["total"].as_i64().unwrap())
    };
    let some = |ids: &[&str]| (ids.iter().map(|s| s.to_string()).collect::<Vec<_>>(), ids.len() as i64);
    assert_eq!(listed(&mut e, &marta, json!({})), some(&["minutes", "terms", "watch"]));
    assert_eq!(listed(&mut e, &ben, json!({})), some(&["minutes", "terms"]));
    assert_eq!(listed(&mut e, &sam, json!({})), some(&["minutes"]));
    assert_eq!(listed(&mut e, &marta, json!({ "filter": "format == 'word'" })), some(&["watch"]));
    assert_eq!(listed(&mut e, &ben, json!({ "filter": "format == 'word'" })), some(&[]));
    assert_eq!(listed(&mut e, &ben, json!({ "filter": "count(about) == 0", "sort": "added_at" })), some(&["minutes"]));
    assert_eq!(listed(&mut e, &ben, json!({ "text": "terms 2026" })), some(&["terms"]));
    assert_eq!(listed(&mut e, &ben, json!({ "text": "credit" })), some(&[]));
    assert_eq!(e.call(&marta, "query", &json!({ "type": "Document", "limit": 1, "offset": 1 }))["total"], 3, "a page says how many there are in all");
    for (who, n) in [(&marta, 3), (&ben, 2), (&sam, 1)] {
        assert_eq!(e.call(who, "metric", &json!({ "name": "Document.count" }))["value"], n);
        assert_eq!(e.call(who, "spread", &json!({ "type": "Document" }))["total"], n);
    }
    assert_eq!(e.call(&marta, "search", &json!({ "type": "Document", "query": "credit watch" }))["results"][0]["object"], "Document/watch");
    assert_eq!(e.call(&ben, "search", &json!({ "type": "Document", "query": "credit watch" }))["results"], json!([]));

    // Opened, it names what it's about and what it mentions, and a mention of a record the reader can't read isn't there.
    let links = |out: &Value| -> Vec<(String, i64)> { out["links"]["links"].as_array().unwrap().iter().map(|l| (l["link"].as_str().unwrap().to_string(), l["count"].as_i64().unwrap())).collect() };
    let hers = e.call(&marta, "read", &json!({ "object": "Document/terms" }));
    assert_eq!(links(&hers), [("about".to_string(), 1), ("mentions".to_string(), 1)], "{hers}");
    assert_eq!(hers["identity"]["title"]["untrusted_text"], "Terms 2026.pdf");
    assert_eq!(hers["links"]["mentioned"][0]["cite"], "Document/terms#chunk.0");
    let his = e.call(&ben, "read", &json!({ "object": "Document/terms" }));
    assert_eq!(links(&his), [("about".to_string(), 1)], "{his}");
    for hidden in ["1600", "Shaky"] {
        assert!(!his.to_string().contains(hidden), "{his}");
    }
    // One they can't read looks the same as one that isn't there, whichever way it's asked for.
    for tool in ["read", "neighbourhood"] {
        let mut hidden = e.call(&ben, tool, &json!({ "object": "Document/watch" }));
        let mut missing = e.call(&ben, tool, &json!({ "object": "Document/nothing" }));
        for out in [&mut hidden, &mut missing] {
            assert_eq!(out["error"], "not_found", "{out}");
        }
        assert_eq!(hidden["message"], missing["message"]);
    }

    // The graph has them beside the record, and leads on from a document.
    let around = |e: &mut Engine<'_>, who: &Actor, object: &str| -> Vec<String> {
        let out = e.call(who, "neighbourhood", &json!({ "object": object }));
        let mut seen = Vec::new();
        for l in out["links"].as_array().unwrap_or_else(|| panic!("{out}")) {
            for r in l["records"].as_array().into_iter().flatten().filter(|_| matches!(l["link"].as_str(), Some("documents" | "mentioned_in" | "about" | "mentions"))) {
                seen.push(format!("{} {}", l["link"].as_str().unwrap(), r["object"].as_str().unwrap()));
            }
        }
        seen.sort();
        seen
    };
    assert_eq!(around(&mut e, &marta, parts), ["documents Document/terms", "mentioned_in Document/minutes", "mentioned_in Document/watch"]);
    assert_eq!(around(&mut e, &ben, parts), ["documents Document/terms", "mentioned_in Document/minutes"]);
    assert_eq!(around(&mut e, &marta, "Document/minutes"), [format!("mentions {parts}"), format!("mentions {shaky}")]);
    assert_eq!(around(&mut e, &ben, "Document/minutes"), [format!("mentions {parts}")]);
    assert_eq!(around(&mut e, &sam, "Document/minutes"), Vec::<String>::new());

    // A set of records leads to its documents and back.
    assert_eq!(listed(&mut e, &marta, json!({ "via": { "type": "Supplier", "link": "Document.about" } })), some(&["terms", "watch"]));
    assert_eq!(listed(&mut e, &ben, json!({ "via": { "type": "Supplier", "link": "Document.about" } })), some(&["terms"]));
    assert_eq!(listed(&mut e, &ben, json!({ "via": { "type": "Supplier", "filter": "preferred", "link": "Document.mentions" } })), some(&["minutes"]));
    for (who, n) in [(&marta, 2), (&ben, 1)] {
        let back = e.call(who, "query", &json!({ "type": "Supplier", "via": { "type": "Document", "ids": ["minutes"], "link": "mentions" } }));
        assert_eq!(back["total"], n, "{back}");
    }
    assert_eq!(e.call(&sam, "query", &json!({ "type": "Document", "via": { "type": "Supplier", "link": "Document.about" } }))["error"], "unknown_type");

    // A record raised above a reader takes its documents with it at once.
    f.client().execute("UPDATE objects.\"Supplier\" SET _level = 2 WHERE _id = 'erp:1492'", &[]).unwrap();
    assert_eq!(listed(&mut e, &ben, json!({})), some(&["minutes"]));
    assert_eq!(around(&mut e, &ben, "Document/minutes"), Vec::<String>::new());
}

#[test]
fn a_person_says_a_mention_is_wrong_and_it_goes_for_everyone() {
    let f = Fixture::new();
    let mut e = f.engine();
    let all: Vec<&str> = f.compiled.ontology.compartments.iter().map(String::as_str).collect();
    let marta = f.actor(&mut e, "marta", "confidential", &all);
    let ben = f.actor(&mut e, "ben", "internal", &["procurement"]);
    keep(&f, &mut e, &marta, "minutes", "Minutes.txt", &[], &["Supplier/erp:1492", "Supplier/erp:1600"]);
    let of = |e: &mut Engine<'_>, who: &Actor| e.call(who, "read", &json!({ "object": "Document/minutes" }))["links"]["links"][0]["count"].clone();
    assert_eq!((of(&mut e, &marta), of(&mut e, &ben)), (json!(2), json!(1)));
    // Ben can't settle one he can't read, and hears only that there's no such record.
    assert_eq!(e.call(&ben, "decide_mention", &json!({ "document": "minutes", "object": "Supplier/erp:1600", "right": false }))["error"], "not_found");
    let said = e.call(&ben, "decide_mention", &json!({ "document": "Document/minutes", "object": "Supplier/erp:1492", "right": false }));
    assert_eq!(said["state"], "rejected", "{said}");
    assert_eq!((of(&mut e, &marta), of(&mut e, &ben)), (json!(1), Value::Null));
    // One taken for right doesn't file the document on the record, which would hide it from Ben.
    assert_eq!(e.call(&marta, "decide_mention", &json!({ "document": "minutes", "object": "Supplier/erp:1600", "right": true }))["state"], "accepted");
    assert_eq!(e.call(&ben, "read", &json!({ "object": "Document/minutes" }))["object"], "Document/minutes");
    let agent = Actor { kind: "agent".to_string(), ..marta.clone() };
    assert_eq!(e.call(&agent, "decide_mention", &json!({ "document": "minutes", "object": "Supplier/erp:1492", "right": true }))["error"], "people_only");
}

#[test]
fn a_kind_comes_from_a_files_name_or_a_person_and_only_ever_raises_it() {
    let mut inputs = read_dir(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples/adventureworks")).unwrap();
    inputs.ontology = inputs.ontology.replace("\r\n", "\n").replacen(
        "\ninterfaces:",
        "\ndocuments:\n  kinds:\n    supplier_contract:\n      meaning: \"A signed agreement with a supplier.\"\n      read: { level: confidential, compartments: [procurement] }\n    manual:\n      meaning: \"A part's manual.\"\n      read: { level: public }\n\ninterfaces:",
        1,
    );
    let compiled = compile_full(&inputs).unwrap_or_else(|o| panic!("{:#?}", o.errors));
    let (name, dsn) = store::seeded("documents", &compiled.ontology, &DATA.replace("{version}", &compiled.version));
    let f = Fixture { compiled, name, dsn };
    let mut e = f.engine();
    let marta = f.actor(&mut e, "marta", "confidential", &["procurement"]);
    let ben = f.actor(&mut e, "ben", "internal", &["procurement"]);
    keep(&f, &mut e, &marta, "contract", "Supplier contract 2026.pdf", &["Supplier/erp:1492"], &[]);
    keep(&f, &mut e, &marta, "letter", "Letter.pdf", &["Supplier/erp:1492"], &[]);
    let kind = |e: &mut Engine<'_>, who: &Actor, id: &str| -> Value {
        let out = e.call(who, "query", &json!({ "type": "Document", "ids": [id], "fields": ["kind", "level"] }));
        out["records"].get(0).map(|r| r["fields"].clone()).unwrap_or(Value::Null)
    };
    assert_eq!(kind(&mut e, &marta, "contract"), json!({ "kind": "supplier_contract", "level": "confidential" }));
    assert_eq!(kind(&mut e, &ben, "contract"), Value::Null, "its kind is above Ben");
    assert_eq!(kind(&mut e, &ben, "letter"), json!({ "kind": null, "level": "internal" }));

    // Ben can't give it a kind he couldn't read it by, and Marta can. It's then as confidential as its kind.
    let give = |e: &mut Engine<'_>, who: &Actor, kind: &str| e.call(who, "set_document_kind", &json!({ "document": "letter", "kind": kind }));
    assert_eq!(give(&mut e, &ben, "supplier_contract")["error"], "not_cleared");
    assert_eq!(give(&mut e, &ben, "poem")["error"], "unknown_kind");
    assert_eq!(give(&mut e, &marta, "supplier_contract")["kind"], "supplier_contract");
    assert_eq!(kind(&mut e, &ben, "letter"), Value::Null);
    assert_eq!(give(&mut e, &ben, "manual")["error"], "not_found");
    // A kind anyone may read doesn't bring it down again, and reading the file again keeps what a person said.
    assert_eq!(give(&mut e, &marta, "manual")["kind"], "manual");
    keep(&f, &mut e, &marta, "letter", "Letter.pdf", &["Supplier/erp:1492"], &[]);
    assert_eq!(kind(&mut e, &marta, "letter"), json!({ "kind": "manual", "level": "confidential" }));
}
