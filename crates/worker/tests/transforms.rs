//! Staged transforms, on unseen, whose model reads its orders and invoices through three steps. A step whose check
//! fails or whose input lost a column is held with the steps after it, so the types they fill keep their last good
//! rows. A held step's reason is counts and names, never a row's values.

use crate::mail::{ERP_ADMIN, repo, run_worker, source, try_worker};
use crate::store;
use postgres::{Client, NoTls};
use serde_json::Value;
use std::path::{Path, PathBuf};

/// A copy of a sample's model folder, with `transforms.yaml` and `bindings.yaml` changed by `change`.
fn model_copy(sample: &Path, to: &Path, change: impl Fn(&mut String, &mut String)) -> PathBuf {
    let _ = std::fs::remove_dir_all(to);
    std::fs::create_dir_all(to.join("connectors")).unwrap();
    std::fs::copy(sample.join("ontology.yaml"), to.join("ontology.yaml")).unwrap();
    for entry in std::fs::read_dir(sample.join("connectors")).unwrap().flatten() {
        std::fs::copy(entry.path(), to.join("connectors").join(entry.file_name())).unwrap();
    }
    let mut bindings = std::fs::read_to_string(sample.join("bindings.yaml")).unwrap().replace("\r\n", "\n");
    let mut transforms = std::fs::read_to_string(sample.join("transforms.yaml")).map(|t| t.replace("\r\n", "\n")).unwrap_or_default();
    change(&mut bindings, &mut transforms);
    std::fs::write(to.join("bindings.yaml"), bindings).unwrap();
    if !transforms.is_empty() {
        std::fs::write(to.join("transforms.yaml"), transforms).unwrap();
    }
    to.to_path_buf()
}

/// Each step's state, in the order they ran.
fn states(sync: &Value) -> Vec<(String, String)> {
    sync["transforms"].as_array().unwrap_or_else(|| panic!("no steps: {sync}")).iter().map(|s| (s["step"].as_str().unwrap().to_string(), s["state"].as_str().unwrap().to_string())).collect()
}

fn step<'v>(sync: &'v Value, name: &str) -> &'v Value {
    sync["transforms"].as_array().unwrap().iter().find(|s| s["step"] == name).unwrap_or_else(|| panic!("no {name}: {sync}"))
}

fn count(client: &mut Client, sql: &str) -> i64 {
    client.query_one(sql, &[]).unwrap().get(0)
}

fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
    list.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
}

#[test]
fn on_unseen_orders_and_invoices_come_through_three_steps_and_a_held_step_keeps_its_types_rows() {
    let source = source();
    let (erp_name, erp) = store::copy_at(ERP_ADMIN, "transforms_erp", &source);
    let (name, dsn) = store::empty("transforms_unseen");
    let raw = std::env::temp_dir().join(format!("{name}-raw"));
    let raw_arg = raw.to_string_lossy().to_string();
    let sample = repo().join("samples/unseen/model");
    let sync = |model: &Path| run_worker("sync", model, &dsn, &["--raw", &raw_arg], &[("SEPIA_SOURCE_ERP_DSN", &erp)])["sync"].clone();
    let mut source_db = Client::connect(&erp, NoTls).unwrap();
    let mut store_db = Client::connect(&dsn, NoTls).unwrap();
    let (orders, invoices) = (count(&mut source_db, "SELECT count(*) FROM auf_k"), count(&mut source_db, "SELECT count(*) FROM rg_k"));
    let valued = count(&mut source_db, "SELECT count(DISTINCT belnr) FROM auf_p");

    // The sample as it is: each step in the order its inputs give, and the same records as the queries they replaced.
    let first = sync(&sample);
    assert_eq!(states(&first), pairs(&[("order_values", "done"), ("orders", "done"), ("invoices", "done")]), "{first}");
    assert_eq!(step(&first, "order_values")["rows"], valued);
    assert_eq!(step(&first, "orders")["rows"], orders);
    assert_eq!(step(&first, "invoices")["rows"], invoices);
    assert_eq!(step(&first, "orders")["checks"][0]["ok"], true, "{first}");
    assert_eq!(count(&mut store_db, "SELECT count(*) FROM objects.\"Order\" WHERE NOT _source_missing"), orders);
    assert_eq!(count(&mut store_db, "SELECT count(*) FROM objects.\"Invoice\" WHERE NOT _source_missing"), invoices);
    assert_eq!(first["types"]["Order"]["quarantined"], 0, "{first}");
    // Each record keeps its ID from the source, as it did before the steps.
    assert_eq!(count(&mut store_db, "SELECT count(*) FROM objects.\"Order\" WHERE _id LIKE 'erp:%'"), orders);
    // What each step did is kept with the sync that loaded after it, and the sync keeps each table's rows.
    let first_sync = first["sync"].as_i64().unwrap();
    assert_eq!(count(&mut store_db, &format!("SELECT count(*) FROM sepia.transform_runs WHERE sync_id = {first_sync} AND state = 'done'")), 3);
    assert_eq!(count(&mut store_db, &format!("SELECT (stats->'tables'->>'erp.public.auf_k')::bigint FROM sepia.syncs WHERE id = {first_sync}")), orders);

    // A column nothing reads is added to the order lines: drift, said, and it still runs.
    source_db.batch_execute("ALTER TABLE auf_p ADD COLUMN notiz text").unwrap();
    let second = sync(&sample);
    assert_eq!(states(&second), pairs(&[("order_values", "drift"), ("orders", "done"), ("invoices", "done")]), "{second}");
    let drift = &step(&second, "order_values")["drift"][0];
    assert_eq!((drift["column"].as_str(), drift["change"].as_str(), drift["read"].as_bool()), (Some("notiz"), Some("added"), Some(false)), "{second}");
    assert_eq!(second["schema_drift"]["erp.public.auf_p"][0]["column"], "notiz", "{second}");

    // A check fails: every customer has several invoices, so a step that wants one each is held. Invoice keeps its last
    // good rows, even one that changed in the source, and nothing of it is marked gone. Order still loads.
    let one_check_more = model_copy(&sample, &std::env::temp_dir().join(format!("{name}-model")), |_, t| {
        *t = t.replace("    checks:\n      - unique: rgnr\n", "    checks:\n      - unique: rgnr\n      - unique: kdnr\n");
    });
    let changed: i64 = source_db.query_one("SELECT min(rgnr)::bigint FROM rg_k", &[]).unwrap().get(0);
    let before: Option<String> = store_db.query_one(&format!("SELECT CAST(dunning_level AS text) FROM objects.\"Invoice\" WHERE _id = 'erp:{changed}'"), &[]).unwrap().get(0);
    source_db.batch_execute(&format!("UPDATE rg_k SET mahn = COALESCE(mahn, 0) + 1 WHERE rgnr = {changed}")).unwrap();
    let third = sync(&one_check_more);
    // The added column stays on the source until somebody has seen it, and is news only once.
    let kept = |c: &mut Client, table: &str| -> Value { c.query_one("SELECT schema_drift FROM sepia.sync_cursors WHERE source = 'erp' AND entity = $1", &[&table]).unwrap().get(0) };
    assert!(third.get("schema_drift").is_none(), "{third}");
    assert_eq!(kept(&mut store_db, "public.auf_p"), second["schema_drift"]["erp.public.auf_p"]);
    let held = step(&third, "invoices");
    assert_eq!((held["state"].as_str(), held["why"].as_str()), (Some("held"), Some("check")), "{third}");
    assert!(held["reason"].as_str().unwrap().starts_with("unique: kdnr failed ("), "{held}");
    assert!(third["types"].get("Order").is_some() && third["types"].get("Invoice").is_none(), "{third}");
    assert_eq!(count(&mut store_db, "SELECT count(*) FROM objects.\"Invoice\" WHERE NOT _source_missing"), invoices);
    let after: Option<String> = store_db.query_one(&format!("SELECT CAST(dunning_level AS text) FROM objects.\"Invoice\" WHERE _id = 'erp:{changed}'"), &[]).unwrap().get(0);
    assert_eq!(after, before, "a held step's type keeps its last good rows");
    // Its reason is in counts and names: nothing of a row's values.
    assert!(!held.to_string().contains(&format!("{changed}")), "{held}");

    // A column a step reads is gone: it's held, and so is the step that reads it, and Order keeps its rows. Invoice,
    // its check back as it was, loads again, the change in the source with it.
    source_db.batch_execute("ALTER TABLE auf_p RENAME COLUMN pr_ct TO preis_ct").unwrap();
    let fourth = sync(&sample);
    assert_eq!(states(&fourth), pairs(&[("order_values", "held"), ("orders", "held"), ("invoices", "done")]), "{fourth}");
    assert_eq!(step(&fourth, "order_values")["why"], "column_gone");
    assert_eq!(step(&fourth, "order_values")["reason"], "erp.public.auf_p.pr_ct is gone, and it reads it.");
    assert_eq!(step(&fourth, "orders")["why"], "upstream");
    assert!(fourth["types"].get("Order").is_none(), "{fourth}");
    assert_eq!(count(&mut store_db, "SELECT count(*) FROM objects.\"Order\" WHERE NOT _source_missing"), orders);
    let now: Option<String> = store_db.query_one(&format!("SELECT CAST(dunning_level AS text) FROM objects.\"Invoice\" WHERE _id = 'erp:{changed}'"), &[]).unwrap().get(0);
    assert_ne!(now, before, "{fourth}");
    // An invoice still links to its order, held as it is: the sample has a few links that go nowhere, but no more
    // than when every step loaded, where a held Order would have cut every invoice's.
    let nowhere = |s: &Value| s["links_with_no_target"].as_i64().unwrap_or(0);
    assert!(nowhere(&fourth) <= nowhere(&first), "{fourth}");

    // A column a binding reads is gone, so nothing loads at all, and the source still says which column it was. Once
    // it's back, there's nothing to say.
    source_db.batch_execute("ALTER TABLE kd_st RENAME COLUMN ort TO stadt").unwrap();
    let stopped = try_worker("sync", &sample, &dsn, &["--raw", &raw_arg], &[("SEPIA_SOURCE_ERP_DSN", &erp)]);
    assert_eq!(stopped["ok"], false, "{stopped}");
    let gone = kept(&mut store_db, "public.kd_st");
    assert!(gone.as_array().unwrap().iter().any(|c| c["change"] == "removed" && c["column"] == "ort"), "{gone}");
    source_db.batch_execute("ALTER TABLE kd_st RENAME COLUMN stadt TO ort").unwrap();
    sync(&sample);
    assert_eq!(kept(&mut store_db, "public.kd_st"), serde_json::json!([]));

    drop(store_db);
    drop(source_db);
    let _ = std::fs::remove_dir_all(&raw);
    let _ = std::fs::remove_dir_all(&one_check_more);
    store::drop(&name);
    store::drop_at(ERP_ADMIN, &erp_name);
}
