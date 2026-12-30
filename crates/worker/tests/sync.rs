//! The whole data path against real Postgres, using throwaway copies of a small AdventureWorks, and the fake supplier
//! for the suppliers' messages. Needs `docker compose up` in `deploy/`, and the sample restored with
//! `samples/adventureworks/seed.sh`. Set SEPIA_PYTHON if `python` isn't right.
//!
//! The small AdventureWorks is `samples/adventureworks/small.sql` run on a copy of the sample: its tables, keys, codes
//! and links in a few hundred rows, so each sync takes seconds. It's made once, as a template on the sample ERP. The
//! browser tests sync the whole sample.

use crate::store;
use postgres::{Client, NoTls};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};

const ERP_ADMIN: &str = "host=127.0.0.1 port=55441 user=erp password=erp-dev dbname=postgres";
const SMALL: &str = include_str!("../../../samples/adventureworks/small.sql");

struct Fixture {
    store: String,
    erp: String,
    erp_url: String,
    raw: PathBuf,
    model: PathBuf,
    store_name: String,
    erp_name: String,
    supplier: Child,
    supplier_url: String,
}

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

impl Fixture {
    fn new() -> Self {
        store::clean(ERP_ADMIN);
        let (store_name, store) = store::empty("sync");
        let small = store::template_at(ERP_ADMIN, "sync", SMALL, Some("adventureworks"), |dsn| Client::connect(dsn, NoTls).unwrap().batch_execute(SMALL).unwrap());
        let (erp_name, _) = store::copy_at(ERP_ADMIN, "sync_erp", &small);
        let raw = std::env::temp_dir().join(format!("{store_name}-raw"));
        let python = std::env::var("SEPIA_PYTHON").unwrap_or_else(|_| "python".to_string());
        let parts: Vec<&str> = python.split_whitespace().collect();
        let (program, prefix) = parts.split_first().unwrap();
        let mut supplier = Command::new(program).args(prefix).arg(repo().join("tests/fakes/supplier.py")).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().expect("python runs");
        let mut line = String::new();
        BufReader::new(supplier.stdout.take().unwrap()).read_line(&mut line).unwrap();
        let port = serde_json::from_str::<Value>(&line).unwrap_or_else(|_| panic!("the supplier didn't start: {line}"))["port"].as_u64().unwrap();
        Self {
            store,
            erp: format!("host=127.0.0.1 port=55441 user=erp password=erp-dev dbname={erp_name}"),
            erp_url: format!("postgresql://erp:erp-dev@127.0.0.1:55441/{erp_name}"),
            raw,
            model: repo().join("samples/adventureworks"),
            store_name,
            erp_name,
            supplier,
            supplier_url: format!("http://127.0.0.1:{port}?key=supplier-test-key"),
        }
    }

    fn sync_with(&self, model: &Path, erp_url: &str) -> Value {
        let python = std::env::var("SEPIA_PYTHON").unwrap_or_else(|_| "python".to_string());
        let output = Command::new(env!("CARGO_BIN_EXE_sepia-worker"))
            .current_dir(repo())
            .arg("sync")
            .arg(model)
            .args(["--store", &self.store, "--python", &python])
            .arg("--raw")
            .arg(&self.raw)
            .env("SEPIA_SOURCE_ERP_DSN", erp_url)
            .env("SEPIA_SOURCE_SUPPLIER_COMMS_DSN", &self.supplier_url)
            .env("SEPIA_ALLOW_LOCAL_SERVICES", "1")
            .output()
            .expect("the worker runs");
        let stdout = String::from_utf8_lossy(&output.stdout);
        serde_json::from_str(stdout.lines().last().unwrap_or_default())
            .unwrap_or_else(|_| panic!("no verdict: {stdout} {}", String::from_utf8_lossy(&output.stderr)))
    }

    fn sync(&self) -> Value {
        let verdict = self.sync_with(&self.model, &self.erp_url);
        assert_eq!(verdict["ok"], true, "{verdict}");
        verdict["sync"].clone()
    }

    fn store(&self) -> Client {
        Client::connect(&self.store, NoTls).unwrap()
    }

    fn erp(&self) -> Client {
        Client::connect(&self.erp, NoTls).unwrap()
    }

    /// A copy of the sample model with one thing changed.
    fn model_with(&self, name: &str, file: &str, from: &str, to: &str) -> PathBuf {
        let dir = self.raw.join(format!("model-{name}"));
        std::fs::create_dir_all(dir.join("connectors")).unwrap();
        for f in ["ontology.yaml", "bindings.yaml"] {
            std::fs::copy(self.model.join(f), dir.join(f)).unwrap();
        }
        for entry in std::fs::read_dir(self.model.join("connectors")).unwrap() {
            let entry = entry.unwrap();
            std::fs::copy(entry.path(), dir.join("connectors").join(entry.file_name())).unwrap();
        }
        let text = std::fs::read_to_string(dir.join(file)).unwrap().replace("\r\n", "\n");
        assert!(text.contains(from), "{file} doesn't contain: {from}");
        std::fs::write(dir.join(file), text.replacen(from, to, 1)).unwrap();
        dir
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = self.supplier.kill();
        let _ = self.supplier.wait();
        let _ = std::fs::remove_dir_all(&self.raw);
        store::drop(&self.store_name);
        if let Ok(mut admin) = Client::connect(ERP_ADMIN, NoTls) {
            let _ = admin.batch_execute(&format!("DROP DATABASE IF EXISTS {} WITH (FORCE)", self.erp_name));
        }
    }
}

fn count(client: &mut Client, sql: &str) -> i64 {
    client.query_one(sql, &[]).unwrap().get(0)
}

fn stats(sync: &Value, ty: &str, field: &str) -> i64 {
    sync["types"][ty][field].as_i64().unwrap_or_else(|| panic!("no {ty}.{field} in {sync}"))
}

#[test]
fn the_data_path() {
    let f = Fixture::new();

    // The first sync: every source row becomes an object, with the right values and links.
    let first = f.sync();
    let mut store = f.store();
    let mut erp = f.erp();
    for (ty, source) in [
        ("Supplier", "purchasing.vendor"),
        ("SupplyOption", "purchasing.productvendor"),
        ("PurchaseOrder", "purchasing.purchaseorderheader"),
        ("OrderLine", "purchasing.purchaseorderdetail"),
        ("Part", "production.product"),
        ("WorkOrder", "production.workorder"),
    ] {
        let want = count(&mut erp, &format!("SELECT count(*) FROM {source}"));
        let got = count(&mut store, &format!("SELECT count(*) FROM objects.\"{ty}\""));
        assert_eq!(got, want, "{ty}");
        assert_eq!(stats(&first, ty, "created"), want, "{ty}");
    }
    // Every type's records are found by id through an index made for it, and the store has measured what it holds.
    let types = count(&mut store, "SELECT count(*) FROM pg_indexes WHERE schemaname = 'objects' AND indexname LIKE '%\\_\\_level'");
    assert!(types > 0);
    assert_eq!(count(&mut store, "SELECT count(*) FROM pg_indexes WHERE schemaname = 'objects' AND indexname LIKE '%\\_\\_by\\_id' AND indexdef LIKE '%USING hash%'"), types);
    assert!(store.query_one("SELECT reltuples FROM pg_class WHERE oid = 'objects.\"OrderLine\"'::regclass", &[]).unwrap().get::<_, f32>(0) > 0.0);
    let bom_with_assembly = count(&mut erp, "SELECT count(*) FROM production.billofmaterials WHERE productassemblyid IS NOT NULL");
    assert_eq!(count(&mut store, "SELECT count(*) FROM objects.\"BomLine\""), bom_with_assembly);

    let vendor = erp.query_one("SELECT businessentityid, name, accountnumber FROM purchasing.vendor ORDER BY 1 LIMIT 1", &[]).unwrap();
    let (vendor_id, vendor_name, account): (i32, String, String) = (vendor.get(0), vendor.get(1), vendor.get(2));
    let stored = store
        .query_one("SELECT name, account_number FROM objects.\"Supplier\" WHERE _id = $1", &[&format!("erp:{vendor_id}")])
        .unwrap();
    assert_eq!(stored.get::<_, String>(0), vendor_name);
    assert_eq!(stored.get::<_, String>(1), account);

    // Enum values are mapped, and money keeps its currency.
    let rejected = count(&mut erp, "SELECT count(*) FROM purchasing.purchaseorderheader WHERE status = 3");
    assert_eq!(count(&mut store, "SELECT count(*) FROM objects.\"PurchaseOrder\" WHERE status = 'rejected'"), rejected);
    assert_eq!(count(&mut store, "SELECT count(*) FROM objects.\"OrderLine\" WHERE unit_price__currency <> 'USD'"), 0);

    // A composite-key link resolves, and every order line points at its order.
    let lines = count(&mut erp, "SELECT count(*) FROM purchasing.purchaseorderdetail");
    assert_eq!(count(&mut store, "SELECT count(*) FROM sepia.links WHERE from_type = 'OrderLine' AND link = 'order'"), lines);
    let joined = count(
        &mut store,
        "SELECT count(*) FROM sepia.links l JOIN objects.\"PurchaseOrder\" o ON o._id = l.to_id WHERE l.from_type = 'OrderLine' AND l.link = 'order'",
    );
    assert_eq!(joined, lines);
    let composite = count(&mut store, "SELECT count(*) FROM sepia.links WHERE link = 'supply_option' AND to_id LIKE 'erp:%|%'");
    assert!(composite > 0, "no composite-key links");

    // History holds each record's first values.
    let first_history = first["history_rows"].as_i64().unwrap();
    assert!(first_history > 0);
    let suppliers = count(&mut erp, "SELECT count(*) FROM purchasing.vendor");
    assert_eq!(count(&mut store, "SELECT count(*) FROM sepia.history WHERE object_type = 'Supplier' AND property = 'name'"), suppliers);

    // The files it read go once it's loaded, and so do those an older sync left. Nothing else in the folder does.
    let left = |name: &str| f.raw.join(name).exists();
    let raw_path: String = store.query_one("SELECT raw_path FROM sepia.syncs WHERE id = 1", &[]).unwrap().get(0);
    assert!(Path::new(&raw_path).starts_with(&f.raw) && !Path::new(&raw_path).exists(), "{raw_path}");
    let just_now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis().to_string();
    for name in ["1700000000000", "notes", &just_now] {
        std::fs::create_dir_all(f.raw.join(name).join("erp")).unwrap();
    }

    // A re-sync with no changes records nothing.
    let same = f.sync();
    assert!(!left("1700000000000") && left("notes") && left(&just_now));
    assert_eq!(same["history_rows"], 0, "{same}");
    assert_eq!(same["links_added"], 0);
    assert_eq!(same["links_removed"], 0);
    assert_eq!(same["levels_changed"], 0);
    assert_eq!(stats(&same, "WorkOrder", "unchanged"), count(&mut erp, "SELECT count(*) FROM production.workorder"));
    assert_eq!(stats(&same, "WorkOrder", "changed"), 0);

    // One changed value: exactly one history row, with the old and new values.
    erp.execute("UPDATE purchasing.vendor SET name = 'Renamed Ltd' WHERE businessentityid = $1", &[&vendor_id]).unwrap();
    let renamed = f.sync();
    nothing_left(&f, &mut store, &renamed);
    assert_eq!(renamed["history_rows"], 1, "{renamed}");
    assert_eq!(stats(&renamed, "Supplier", "changed"), 1);
    assert_eq!(stats(&renamed, "Supplier", "unchanged"), suppliers - 1);
    let change = store
        .query_one(
            "SELECT property, old_value::text, new_value::text, source FROM sepia.history WHERE sync_id = $1",
            &[&renamed["sync"].as_i64().unwrap()],
        )
        .unwrap();
    assert_eq!(change.get::<_, String>(0), "name");
    assert_eq!(change.get::<_, String>(1), serde_json::to_string(&vendor_name).unwrap());
    assert_eq!(change.get::<_, String>(2), "\"Renamed Ltd\"");
    assert_eq!(change.get::<_, String>(3), "erp");

    // A changed link is recorded too.
    let (order_id, old_vendor): (i32, i32) = {
        let row = erp.query_one("SELECT purchaseorderid, vendorid FROM purchasing.purchaseorderheader ORDER BY 1 LIMIT 1", &[]).unwrap();
        (row.get(0), row.get(1))
    };
    let other: i32 = erp.query_one("SELECT businessentityid FROM purchasing.vendor WHERE businessentityid <> $1 LIMIT 1", &[&old_vendor]).unwrap().get(0);
    erp.execute("UPDATE purchasing.purchaseorderheader SET vendorid = $1 WHERE purchaseorderid = $2", &[&other, &order_id]).unwrap();
    let relinked = f.sync();
    nothing_left(&f, &mut store, &relinked);
    assert_eq!(count(&mut store, &format!("SELECT count(*) FROM sepia.links WHERE from_type = 'PurchaseOrder' AND link = 'supplier' AND from_id = 'erp:{order_id}' AND to_id = 'erp:{other}'")), 1);
    assert_eq!(count(&mut store, &format!("SELECT count(*) FROM sepia.links WHERE from_type = 'PurchaseOrder' AND link = 'supplier' AND from_id = 'erp:{order_id}'")), 1, "the old link is gone");
    // The order's lines link to the supplier's terms, so those move with it. The rest don't.
    let moved = count(&mut store, &format!("SELECT count(*) FROM sepia.history WHERE sync_id = {} AND property = 'link:supplier'", relinked["sync"]));
    assert_eq!(moved, 2, "one removed and one added, {relinked}");
    assert_eq!(stats(&relinked, "PurchaseOrder", "changed"), 0, "the order's own properties didn't change");

    // A row that disappears: the record stays, marked as missing, with its links.
    let work_order: i32 = erp.query_one("SELECT workorderid FROM production.workorder ORDER BY 1 LIMIT 1", &[]).unwrap().get(0);
    let work_id = format!("erp:{work_order}");
    let links_before = count(&mut store, &format!("SELECT count(*) FROM sepia.links WHERE from_type = 'WorkOrder' AND from_id = '{work_id}'"));
    erp.execute("DELETE FROM production.workorderrouting WHERE workorderid = $1", &[&work_order]).unwrap();
    erp.execute("DELETE FROM production.workorder WHERE workorderid = $1", &[&work_order]).unwrap();
    let gone = f.sync();
    nothing_left(&f, &mut store, &gone);
    assert_eq!(stats(&gone, "WorkOrder", "missing"), 1, "{gone}");
    assert_eq!(gone["links_removed"], 0, "a missing record keeps its links");
    let kept = store.query_one("SELECT _source_missing FROM objects.\"WorkOrder\" WHERE _id = $1", &[&work_id]).unwrap();
    assert!(kept.get::<_, bool>(0));
    assert_eq!(count(&mut store, &format!("SELECT count(*) FROM sepia.links WHERE from_type = 'WorkOrder' AND from_id = '{work_id}'")), links_before);
    assert_eq!(
        count(&mut store, &format!("SELECT count(*) FROM sepia.history WHERE object_id = '{work_id}' AND property = 'source_missing' AND sync_id = {}", gone["sync"])),
        1
    );

    // It stays missing without being counted again.
    let still_gone = f.sync();
    assert_eq!(still_gone["history_rows"], 0, "{still_gone}");
    assert_eq!(stats(&still_gone, "WorkOrder", "missing"), 0);

    // Bad data: the row goes to quarantine with a reason, the record keeps its last good values, and
    // lines that require that order go with it.
    let bad_order: i32 = erp
        .query_one(
            "SELECT h.purchaseorderid FROM purchasing.purchaseorderheader h JOIN purchasing.purchaseorderdetail d USING (purchaseorderid) WHERE h.purchaseorderid <> $1 ORDER BY 1 LIMIT 1",
            &[&order_id],
        )
        .unwrap()
        .get(0);
    let bad_id = format!("erp:{bad_order}");
    let good_status: String = store.query_one("SELECT status FROM objects.\"PurchaseOrder\" WHERE _id = $1", &[&bad_id]).unwrap().get(0);
    let original_status: i16 = erp.query_one("SELECT status FROM purchasing.purchaseorderheader WHERE purchaseorderid = $1", &[&bad_order]).unwrap().get(0);
    let lines_of_bad = count(&mut erp, &format!("SELECT count(*) FROM purchasing.purchaseorderdetail WHERE purchaseorderid = {bad_order}"));
    let line_links_before = count(&mut store, "SELECT count(*) FROM sepia.links WHERE from_type = 'OrderLine' AND link = 'order'");
    erp.batch_execute(&format!("ALTER TABLE purchasing.purchaseorderheader DROP CONSTRAINT IF EXISTS ck_purchaseorderheader_status; UPDATE purchasing.purchaseorderheader SET status = 9 WHERE purchaseorderid = {bad_order}")).unwrap();
    let quarantined = f.sync();
    nothing_left(&f, &mut store, &quarantined);
    assert_eq!(stats(&quarantined, "PurchaseOrder", "quarantined"), 1, "{quarantined}");
    assert_eq!(stats(&quarantined, "OrderLine", "quarantined"), lines_of_bad, "lines that require the order");
    assert_eq!(quarantined["history_rows"], 0, "nothing changes, {quarantined}");
    assert_eq!(quarantined["links_removed"], 0);
    assert_eq!(count(&mut store, "SELECT count(*) FROM sepia.links WHERE from_type = 'OrderLine' AND link = 'order'"), line_links_before);
    let held = store.query_one("SELECT status, _quarantined, _source_missing FROM objects.\"PurchaseOrder\" WHERE _id = $1", &[&bad_id]).unwrap();
    assert_eq!(held.get::<_, String>(0), good_status);
    assert!(held.get::<_, bool>(1));
    assert!(!held.get::<_, bool>(2), "bad isn't the same as missing");
    let reasons: String = store.query_one("SELECT reasons::text FROM sepia.quarantine WHERE object_type = 'PurchaseOrder' AND object_id = $1 AND resolved_sync IS NULL", &[&bad_id]).unwrap().get(0);
    assert!(reasons.contains("`status`") && reasons.contains("'9'"), "{reasons}");

    // Fixing the source clears it.
    erp.execute("UPDATE purchasing.purchaseorderheader SET status = $1 WHERE purchaseorderid = $2", &[&original_status, &bad_order]).unwrap();
    let fixed = f.sync();
    nothing_left(&f, &mut store, &fixed);
    assert_eq!(fixed["open_quarantine"], 0, "{fixed}");
    assert_eq!(fixed["history_rows"], 0, "the values are back to what they were");
    assert!(!store.query_one("SELECT _quarantined FROM objects.\"PurchaseOrder\" WHERE _id = $1", &[&bad_id]).unwrap().get::<_, bool>(0));

    // An invariant from the ontology runs on source rows.
    let line: i32 = erp.query_one("SELECT purchaseorderdetailid FROM purchasing.purchaseorderdetail ORDER BY 1 LIMIT 1", &[]).unwrap().get(0);
    erp.execute("UPDATE purchasing.purchaseorderdetail SET rejectedqty = receivedqty + 1 WHERE purchaseorderdetailid = $1", &[&line]).unwrap();
    let broken = f.sync();
    nothing_left(&f, &mut store, &broken);
    assert_eq!(stats(&broken, "OrderLine", "quarantined"), 1, "{broken}");
    let reasons: String = store.query_one("SELECT reasons::text FROM sepia.quarantine WHERE object_type = 'OrderLine' AND resolved_sync IS NULL", &[]).unwrap().get(0);
    assert!(reasons.contains("It breaks"), "{reasons}");
    erp.execute("UPDATE purchasing.purchaseorderdetail SET rejectedqty = 0 WHERE purchaseorderdetailid = $1", &[&line]).unwrap();
    f.sync();

    // Security levels: a raise and a `from` are stored on each record, and lift when the data changes.
    let model = f.model_with(
        "raise",
        "ontology.yaml",
        "  PurchaseOrder:\n",
        "  PurchaseOrder:\n",
    );
    let text = std::fs::read_to_string(model.join("ontology.yaml")).unwrap().replace("\r\n", "\n");
    let order_raise = "      raise:
        - from: supplier
";
    let order_at = text.find("  PurchaseOrder:
").unwrap();
    let order_sec = order_at + text[order_at..].find(order_raise).unwrap();
    let mut patched = text.clone();
    patched.insert_str(order_sec + order_raise.len(), "        - when: \"status == 'rejected'\"
          to: restricted
");
    std::fs::write(model.join("ontology.yaml"), patched).unwrap();
    let raised = f.sync_with(&model, &f.erp_url);
    assert_eq!(raised["ok"], true, "{raised}");
    let restricted = 3; // The position of `restricted` in the model's levels.
    let internal = 1;
    let rejected_now = count(&mut store, "SELECT count(*) FROM objects.\"PurchaseOrder\" WHERE status = 'rejected'");
    assert_eq!(count(&mut store, &format!("SELECT count(*) FROM objects.\"PurchaseOrder\" WHERE _level = {restricted}")), rejected_now);
    let lines_raised = count(
        &mut store,
        "SELECT count(*) FROM objects.\"OrderLine\" c JOIN sepia.links l ON l.from_type = 'OrderLine' AND l.link = 'order' AND l.from_id = c._id
         JOIN objects.\"PurchaseOrder\" p ON p._id = l.to_id WHERE p.status = 'rejected' AND c._level <> 3",
    );
    assert_eq!(lines_raised, 0, "every line of a rejected order is raised");
    assert!(count(&mut store, &format!("SELECT count(*) FROM objects.\"OrderLine\" WHERE _level = {internal}")) > 0, "other lines aren't");

    // Syncing again doesn't churn levels.
    let again = f.sync_with(&model, &f.erp_url);
    assert_eq!(again["sync"]["history_rows"], 0, "{again}");

    // The level drops when the reason goes away, for the records that follow it too.
    let lowered = f.sync();
    nothing_left(&f, &mut store, &lowered);
    assert!(lowered["levels_changed"].as_i64().unwrap() > 0, "{lowered}");
    assert_eq!(count(&mut store, &format!("SELECT count(*) FROM objects.\"PurchaseOrder\" WHERE _level = {restricted}")), 0);
    assert_eq!(count(&mut store, &format!("SELECT count(*) FROM objects.\"OrderLine\" WHERE _level = {restricted}")), 0);
    let confidential = 2;
    let watched = count(&mut store, "SELECT count(*) FROM objects.\"Supplier\" WHERE credit_rating = 5");
    assert!(watched > 0);
    assert_eq!(count(&mut store, &format!("SELECT count(*) FROM objects.\"Supplier\" WHERE _level = {confidential}")), watched);
    let unraised = count(
        &mut store,
        "SELECT count(*) FROM objects.\"PurchaseOrder\" o JOIN sepia.links l ON l.from_type = 'PurchaseOrder' AND l.link = 'supplier' AND l.from_id = o._id
         JOIN objects.\"Supplier\" s ON s._id = l.to_id WHERE s.credit_rating = 5 AND o._level <> 2",
    );
    assert_eq!(unraised, 0, "every order with a supplier on the watch is raised");

    // A failed load changes nothing: this raise can't run in the store, so the sync stops at the end.
    let before: i64 = count(&mut store, "SELECT count(*) FROM sepia.syncs");
    let failing = text.replacen(
        "      raise:
        - from: order
",
        "      raise:
        - from: order
        - when: \"unit_price > unit_price\"
          to: restricted
",
        1,
    );
    assert_ne!(failing, text);
    let model = f.model_with("fail", "bindings.yaml", "language: \"0.1\"", "language: \"0.1\"");
    std::fs::write(model.join("ontology.yaml"), failing).unwrap();
    erp.execute("UPDATE purchasing.vendor SET name = 'Should Not Land' WHERE businessentityid = $1", &[&vendor_id]).unwrap();
    let failed = f.sync_with(&model, &f.erp_url);
    assert_eq!(failed["ok"], false, "{failed}");
    assert_eq!(failed["errors"][0]["code"], "load_failed", "{failed}");
    assert_eq!(count(&mut store, "SELECT count(*) FROM sepia.syncs"), before, "no sync recorded");
    assert_eq!(count(&mut store, "SELECT count(*) FROM objects.\"Supplier\" WHERE name = 'Should Not Land'"), 0, "nothing landed");
    erp.execute("UPDATE purchasing.vendor SET name = 'Renamed Ltd' WHERE businessentityid = $1", &[&vendor_id]).unwrap();

    // A source table that isn't there is reported before anything of that source runs, with what's available. The
    // ERP is left out, and the suppliers' messages still sync.
    let suppliers_before = count(&mut store, "SELECT count(*) FROM objects.\"Supplier\" WHERE NOT _source_missing");
    let model = f.model_with("missing", "bindings.yaml", "from: erp.Purchasing.Vendor", "from: erp.Purchasing.Vendors");
    let missing = f.sync_with(&model, &f.erp_url);
    assert_eq!(missing["ok"], true, "the other source still syncs: {missing}");
    assert_eq!(missing["errors"][0]["code"], "table_missing", "{missing}");
    assert_eq!(missing["errors"][0]["source"], "erp", "{missing}");
    assert!(missing["errors"][0]["fix"].as_str().unwrap().contains("purchasing.vendor"), "{missing}");
    assert_eq!(missing["sync"]["sources"]["erp"]["state"], "failed", "{missing}");
    assert_eq!(missing["sync"]["sources"]["supplier_comms"]["state"], "read", "{missing}");
    assert!(missing["sync"]["types"].get("Supplier").is_none(), "{missing}");
    assert_eq!(count(&mut store, "SELECT count(*) FROM objects.\"Supplier\" WHERE NOT _source_missing"), suppliers_before, "the ERP's records aren't gone");

    // A column that isn't there says which binding is wrong, and leaves its source out.
    let model = f.model_with("column", "bindings.yaml", "name: Name", "name: NoSuchColumn");
    let bad_column = f.sync_with(&model, &f.erp_url);
    assert_eq!(bad_column["errors"][0]["code"], "column_gone", "{bad_column}");
    assert_eq!(bad_column["errors"][0]["source"], "erp", "{bad_column}");
    assert!(bad_column["errors"][0]["path"].as_str().unwrap().contains("Supplier"));
    assert!(bad_column["errors"][0]["message"].as_str().unwrap().contains("`NoSuchColumn`"), "it names the column: {bad_column}");
    assert_eq!(bad_column["sync"]["sources"]["supplier_comms"]["state"], "read", "{bad_column}");

    // A source that's down is reported, and changes nothing of its own.
    let down = f.sync_with(&f.model, "postgresql://erp:wrong@127.0.0.1:55441/nope");
    assert_eq!(down["errors"][0]["code"], "source_unreachable", "{down}");
    assert_eq!(down["sync"]["sources"]["erp"]["state"], "failed", "{down}");
    assert_eq!(count(&mut store, "SELECT count(*) FROM objects.\"Supplier\" WHERE _source_missing"), 0, "{down}");
    assert!(!down.to_string().contains("wrong"), "a login must never appear in an error: {down}");
}

/// Working out every level, signal and search entry again finds nothing the last sync missed.
fn nothing_left(f: &Fixture, store: &mut Client, sync: &Value) {
    assert!(sync["flags"].get("problem").is_none() && sync["search"]["entries_changed"].is_number(), "{sync}");
    let kept: bool = store.query_one("SELECT stats ? 'checked' FROM sepia.syncs WHERE id = $1", &[&sync["sync"].as_i64().unwrap()]).unwrap().get(0);
    assert!(kept, "the next sync starts from this one: {sync}");
    let inputs = sepia_ontology::read_dir(&f.model).unwrap();
    let compiled = sepia_ontology::compile_full(&inputs).unwrap_or_else(|o| panic!("{:#?}", o.errors));
    let checker = sepia_ontology::check::Checker::new(&compiled.ontology, compiled.bindings.as_ref(), &compiled.profiles);
    checker.run();
    assert_eq!(sepia_schema::apply_levels(store, &compiled.ontology, None).unwrap(), 0, "a level was missed: {sync}");
    let signals = sepia_actions::flags::refresh(store, &compiled, &checker, None).unwrap();
    assert_eq!((signals["opened"].as_i64(), signals["closed"].as_i64()), (Some(0), Some(0)), "a signal was missed: {signals} after {sync}");
    let search = sepia_search::index::update(store, &compiled).unwrap();
    assert_eq!((search["entries_changed"].as_i64(), search["entries_removed"].as_i64()), (Some(0), Some(0)), "search missed something: {search} after {sync}");
}

/// Every record's level, by type and id.
fn levels(store: &mut Client) -> Vec<(String, String, i32)> {
    let mut out = Vec::new();
    for ty in ["Supplier", "PurchaseOrder", "OrderLine"] {
        for row in store.query(&format!("SELECT _id, _level FROM objects.\"{ty}\" ORDER BY _id"), &[]).unwrap() {
            out.push((ty.to_string(), row.get(0), row.get(1)));
        }
    }
    out
}

#[test]
fn levels_worked_out_for_what_changed_are_the_same_as_working_out_everything() {
    let f = Fixture::new();
    f.sync();
    let mut store = f.store();
    let mut erp = f.erp();
    let confidential = 2;
    // One supplier stays on the watch, and up to two others come off it.
    let staying: i32 = erp.query_one("SELECT businessentityid FROM purchasing.vendor WHERE creditrating = 5 ORDER BY 1 LIMIT 1", &[]).unwrap().get(0);
    let watched: Vec<i32> = erp.query("SELECT businessentityid FROM purchasing.vendor WHERE creditrating = 5 ORDER BY 1 OFFSET 1 LIMIT 2", &[]).unwrap().iter().map(|r| r.get(0)).collect();
    let calm: Vec<i32> = erp.query("SELECT businessentityid FROM purchasing.vendor WHERE creditrating <> 5 ORDER BY 1 LIMIT 2", &[]).unwrap().iter().map(|r| r.get(0)).collect();
    assert!(!watched.is_empty() && calm.len() == 2, "{watched:?} {calm:?}");

    // Nothing changed, so nothing is worked out.
    let same = f.sync();
    assert_eq!(same["levels_worked_out"], 0, "{same}");

    // Two suppliers go on the watch and others come off it, and an order moves from a calm supplier to one that's
    // still watched, so it's raised by its link alone.
    let moved: i32 = erp
        .query_one("SELECT purchaseorderid FROM purchasing.purchaseorderheader WHERE vendorid <> ALL($1) AND vendorid IN (SELECT businessentityid FROM purchasing.vendor WHERE creditrating <> 5) ORDER BY 1 LIMIT 1", &[&calm])
        .unwrap()
        .get(0);
    erp.execute("UPDATE purchasing.vendor SET creditrating = 1 WHERE businessentityid = ANY($1)", &[&watched]).unwrap();
    erp.execute("UPDATE purchasing.vendor SET creditrating = 5 WHERE businessentityid = ANY($1)", &[&calm]).unwrap();
    erp.execute("UPDATE purchasing.purchaseorderheader SET vendorid = $1 WHERE purchaseorderid = $2", &[&staying, &moved]).unwrap();
    let changed = f.sync();
    nothing_left(&f, &mut store, &changed);
    let worked_out = changed["levels_worked_out"].as_i64().unwrap_or_else(|| panic!("it worked out everything: {changed}"));
    let all = count(&mut store, "SELECT (SELECT count(*) FROM objects.\"Supplier\") + (SELECT count(*) FROM objects.\"PurchaseOrder\") + (SELECT count(*) FROM objects.\"OrderLine\")");
    assert!(worked_out > 0 && worked_out < all / 2, "{worked_out} of {all}");
    assert!(changed["levels_changed"].as_i64().unwrap() > 0, "{changed}");
    for (vendor, level) in watched.iter().map(|v| (v, 1)).chain(calm.iter().map(|v| (v, confidential))) {
        let id = format!("erp:{vendor}");
        let stored: i32 = store.query_one("SELECT _level FROM objects.\"Supplier\" WHERE _id = $1", &[&id]).unwrap().get(0);
        assert_eq!(stored, level, "supplier {id}");
    }
    let order = format!("erp:{moved}");
    let order_level: i32 = store.query_one("SELECT _level FROM objects.\"PurchaseOrder\" WHERE _id = $1", &[&order]).unwrap().get(0);
    assert_eq!(order_level, confidential, "the order that moved to a watched supplier is raised");

    // Working everything out again finds nothing to change.
    let before = levels(&mut store);
    let inputs = sepia_ontology::read_dir(&f.model).unwrap();
    let compiled = sepia_ontology::compile_full(&inputs).unwrap_or_else(|o| panic!("{:#?}", o.errors));
    let mut txn = store.transaction().unwrap();
    assert_eq!(sepia_schema::apply_levels(&mut txn, &compiled.ontology, None).unwrap(), 0, "a full recompute moved levels the sync didn't");
    txn.rollback().unwrap();
    assert_eq!(levels(&mut store), before);
}
