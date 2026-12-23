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
