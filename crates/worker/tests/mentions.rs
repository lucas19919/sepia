//! Finding the records a document names, through the real worker: new documents, and records that are new or renamed
//! after them, on two samples whose records have nothing in common.
//! Needs the store from `docker compose up` in `deploy/`.

use crate::store;
use postgres::{Client, NoTls};
use sepia_ontology::{Compiled, compile_full, read_dir};
use std::path::{Path, PathBuf};
use std::process::Command;

const SYNCED: &str = "INSERT INTO sepia.model_versions (version, language, model) VALUES ('{version}', '0.1', '{}');
INSERT INTO sepia.syncs (version) VALUES ('{version}');\n";

const SUPPLIERS: &str = r#"
INSERT INTO objects."Supplier" (_id, _source, _level, _first_sync, _last_change, name, account_number, preferred, active, credit_rating) VALUES
    ('erp:1492', 'erp', 1, 1, 1, 'Bike Parts Co', 'BIKEPA0001', true, true, 1),
    ('erp:1600', 'erp', 2, 1, 1, 'Shaky Frames Ltd', 'SHAKYF0001', false, true, 5),
    ('erp:1700', 'erp', 1, 1, 1, 'Allen', 'ALLENS0001', false, true, 2);
"#;

const CUSTOMERS: &str = r#"
INSERT INTO objects."Customer" (_id, _source, _level, _first_sync, _last_change, name, account_number, email) VALUES
    ('billing:c1', 'billing', 1, 1, 1, 'Tannbrück Möbel GmbH', 'K-10422', 'einkauf@tannbrueck.example'),
    ('billing:c2', 'billing', 1, 1, 1, 'Osterkamp Stahl AG', 'K-10423', NULL);
"#;

struct Fixture {
    compiled: Compiled,
    model: PathBuf,
    name: String,
    dsn: String,
}

impl Fixture {
    fn new(sample: &str, data: &str) -> Self {
        let model = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples").join(sample);
        let compiled = compile_full(&read_dir(&model).unwrap()).unwrap_or_else(|o| panic!("{sample} doesn't compile: {:#?}", o.errors));
        let (name, dsn) = store::seeded("mentions", &compiled.ontology, &format!("{}{data}", SYNCED.replace("{version}", &compiled.version)));
        Self { compiled, model, name, dsn }
    }

    fn client(&self) -> Client {
        Client::connect(&self.dsn, NoTls).unwrap()
    }

    fn document(&self, id: &str, title: &str, says: &[&str]) {
        let mut client = self.client();
        client.execute("INSERT INTO sepia.documents (id, source, filename, sha256, level, title) VALUES ($1, 'files', $2, $1, 1, $2)", &[&id, &title]).unwrap();
        for (n, said) in says.iter().enumerate() {
            client.execute("INSERT INTO sepia.passages (source_kind, document_id, chunk_index, page, text) VALUES ('document', $1, $2, $3, $4)", &[&id, &(n as i32), &(n as i32 + 1), said]).unwrap();
        }
    }

    /// Runs the outbox once, and gives every mention there is: the document, the record, how, the words and the page.
    fn found(&self) -> Vec<String> {
        let output = Command::new(env!("CARGO_BIN_EXE_sepia-worker")).arg("outbox").arg(&self.model).args(["--once", "--store", &self.dsn]).output().unwrap();
        assert!(output.status.success(), "{} {}", String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
        self.client()
            .query("SELECT concat_ws(' ', document_id, object_id, how, '`' || said || '`', page) FROM sepia.document_mentions WHERE state = 'found' ORDER BY document_id, object_id", &[])
            .unwrap()
            .iter()
            .map(|r| r.get(0))
            .collect()
    }

    /// A record's value as a sync leaves it: in its table, with a line in the history.
    fn synced(&self, sql: &str, ty: &str, id: &str, property: &str, value: &str) {
        let mut client = self.client();
        let sync: i64 = client.query_one("INSERT INTO sepia.syncs (version) VALUES ($1) RETURNING id", &[&self.compiled.version]).unwrap().get(0);
        client.batch_execute(sql).unwrap();
        client.execute("INSERT INTO sepia.history (sync_id, object_type, object_id, property, new_value, source) VALUES ($1, $2, $3, $4, to_jsonb($5::text), 'test')", &[&sync, &ty, &id, &property, &value]).unwrap();
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        store::drop(&self.name);
    }
}

#[test]
fn documents_are_looked_through_for_the_suppliers_they_name_by_number_and_then_by_name() {
    let f = Fixture::new("adventureworks", SUPPLIERS);
    f.document("d1", "Order confirmation", &["Bike Parts Co confirms the order.", "Our account with you: BIKEPA0001. A copy went to Shaky Frames."]);
    f.document("d2", "Shaky_Frames_Ltd_terms", &["Allen will call back about the terms."]);
    // A number beats a name wherever it stands, a file's name counts, and one word alone, such as Allen, doesn't.
    let first = ["d1 erp:1492 number `BIKEPA0001` 2", "d1 erp:1600 name `Shaky Frames` 2", "d2 erp:1600 name `Shaky_Frames_Ltd`"];
    assert_eq!(f.found(), first);
    assert_eq!(f.found(), first, "looking again finds the same");

    // What a person said is wrong isn't found again, even when the document is read again.
    f.client().batch_execute("UPDATE sepia.document_mentions SET state = 'rejected' WHERE document_id = 'd1' AND object_id = 'erp:1600'; UPDATE sepia.documents SET named_at = NULL;").unwrap();
    assert_eq!(f.found(), [first[0], first[2]]);

    // It's never a link, which would hide the document from whoever can't read the supplier.
    let links: i64 = f.client().query_one("SELECT count(*) FROM sepia.document_links", &[]).unwrap().get(0);
    assert_eq!(links, 0);
}

#[test]
fn a_customer_that_comes_or_is_renamed_after_a_document_is_found_in_it() {
    let f = Fixture::new("crm", CUSTOMERS);
    f.document("letter", "Brief", &["Sehr geehrte Damen und Herren,\nKessler Bau GmbH & Co. KG, Kundennummer K-10424, übernimmt den Auftrag von Tannbrück Möbel."]);
    f.document("table", "Kunden", &["Nr. | Firma | E-Mail\nK 10423 | Osterkamp | -\n7 | Tannbrück | Einkauf@Tannbrueck.example"]);
    let known = ["letter billing:c1 name `Tannbrück Möbel` 1", "table billing:c1 number `Einkauf@Tannbrueck.example` 1", "table billing:c2 number `K 10423` 1"];
    assert_eq!(f.found(), known);

    // A customer a sync brings later is found in what was there already.
    f.synced(
        "INSERT INTO objects.\"Customer\" (_id, _source, _level, _first_sync, _last_change, name, account_number) VALUES ('billing:c3', 'billing', 1, 2, 2, 'Kessler Bau GmbH & Co. KG', 'K-10424')",
        "Customer",
        "billing:c3",
        "name",
        "Kessler Bau GmbH & Co. KG",
    );
    let mut now = known.to_vec();
    now.insert(1, "letter billing:c3 number `K-10424` 1");
    assert_eq!(f.found(), now);

    // One renamed isn't found by the name it had.
    f.synced("UPDATE objects.\"Customer\" SET name = 'Lindental Möbel GmbH', email = NULL WHERE _id = 'billing:c1'", "Customer", "billing:c1", "name", "Lindental Möbel GmbH");
    assert_eq!(f.found(), [now[1], now[3]]);
}

#[test]
fn a_document_that_uses_a_customers_other_name_names_that_customer() {
    let f = Fixture::new("crm", CUSTOMERS);
    f.document("letter", "Brief", &["Lindenwerk nimmt das Angebot an."]);
    f.document("old", "Vertrag", &["Vertrag mit Alte Mühle Handels GmbH."]);
    assert!(f.found().is_empty());

    // One word is enough when a person said it means this customer. A customer merged into another one keeps its name.
    f.client()
        .batch_execute(
            "INSERT INTO sepia.aliases (object_type, object_id, name, added_by) VALUES ('Customer', 'billing:c1', 'Lindenwerk', 'marta');
             INSERT INTO sepia.folds (object_type, from_id, into_id, folded_by, from_level, into_level, record, rows, links)
                 VALUES ('Customer', 'billing:c0', 'billing:c2', 'marta', 1, 1, '{\"name\": \"Alte Mühle Handels GmbH\"}', '{billing:c0}', '[]');
             UPDATE sepia.documents SET named_at = NULL;",
        )
        .unwrap();
    assert_eq!(f.found(), ["letter billing:c1 name `Lindenwerk` 1", "old billing:c2 name `Alte Mühle Handels GmbH` 1"]);
}
