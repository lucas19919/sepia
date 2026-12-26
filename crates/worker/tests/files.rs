//! Files and lists as sources: the file connector reads CSV, JSON, JSON lines and Parquet from a
//! folder, each file or pattern of files a table, and reads again only the files whose contents changed. A file that
//! won't read says which file and line, never what's in it, and nothing outside the folder is ever read. A folder
//! profiles and onboards like any other source, and what nobody has classified stays at the top.
//!
//! Its domain is a wholesaler's price list and daily stock exports, unlike maritime's sanctions list, which the
//! `sources` suite reads from a file. Needs the store from `docker compose up` in `deploy/`, and Python with the
//! connectors' packages. The sources are named for this suite alone, `fx_...`, because their folders are in the
//! environment of the worker each test starts.

use crate::fake_model::FakeModel;
use crate::store;
use postgres::{Client, NoTls};
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

/// Values in the files that must never come back in an error, or reach a model not cleared for them.
const SECRET_PART: &str = "Geheimteil-7731";
const SECRET_PRICE: &str = "4711.93";

const ONTOLOGY: &str = r#"
language: "0.1"
levels: [public, internal, confidential, restricted]
object_types:
  Part:
    meaning: "Something the wholesaler sells us, at the price its list gives."
    title: sku
    properties:
      sku: { type: string, required: true, meaning: "The wholesaler's number for it." }
      name: { type: string, meaning: "What it's called." }
      price: { type: decimal, meaning: "Its list price, in euros." }
      valid_from: { type: date, meaning: "The day the price holds from." }
    security:
      read: { level: internal }
  StockCount:
    meaning: "How many of a part the wholesaler had on one day, from its daily export."
    title: sku
    properties:
      sku: { type: string, required: true, meaning: "The part's number." }
      day: { type: date, required: true, meaning: "The day it was counted." }
      count: { type: integer, meaning: "How many there were." }
    security:
      read: { level: internal }
  Supplier:
    meaning: "A firm the wholesaler buys from."
    title: name
    properties:
      code: { type: string, required: true, meaning: "Its code." }
      name: { type: string, meaning: "Its name." }
    security:
      read: { level: internal }
  Rate:
    meaning: "What one unit of a currency was worth in euros, when the wholesaler last said."
    title: currency
    properties:
      currency: { type: string, required: true, meaning: "The currency's code." }
      rate: { type: decimal, meaning: "Euros for one unit." }
      at: { type: timestamp, meaning: "When the rate was taken." }
    security:
      read: { level: internal }
"#;

const BINDINGS: &str = r#"
language: "0.1"
sources:
  fx_prices: { connector: files, timezone: UTC }
bindings:
  - object_type: Part
    from: fx_prices.files.parts
    source_key: sku
    incremental: { column: _file_modified }
    columns:
      sku: sku
      name: name
      price: price
      valid_from: valid_from
  - object_type: StockCount
    from: fx_prices.stock.counts
    source_key: [sku, day]
    incremental: { column: _file_modified }
    columns:
      sku: sku
      day: day
      count: count
  - object_type: Supplier
    from: fx_prices.files.suppliers
    source_key: code
    incremental: { column: _file_modified }
    columns:
      code: code
      name: name
  - object_type: Rate
    from: fx_prices.files.rates
    source_key: currency
    incremental: { column: _file_modified }
    columns:
      currency: currency
      rate: rate
      at: at
"#;

/// The source's profile: which file, or pattern of files, is which table. Every column of the parts but the price has
/// its type found from its values.
const PROFILE: &str = r#"
connector: fx_prices
type: files
security: { level: public }
files:
  tables:
    files.parts: { files: parts.csv, key: sku, columns: { price: decimal } }
    stock.counts: { files: "exports/*.jsonl", key: [sku, day] }
    files.suppliers: { files: suppliers.json, records: suppliers, key: code }
    files.rates: { files: rates.parquet, key: currency }
"#;

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn python() -> String {
    std::env::var("SEPIA_PYTHON").unwrap_or_else(|_| "python".to_string())
}

/// A folder of its own for a test, emptied first.
fn scratch(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("sepia-files-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

/// A Parquet file of rates, written by DuckDB, with a time that has a zone.
fn write_rates(path: &Path, eur_usd: &str) {
    let db = duckdb::Connection::open_in_memory().unwrap();
    let file = path.to_string_lossy().replace('\\', "/");
    db.execute_batch(&format!(
        "COPY (SELECT * FROM (VALUES ('USD', {eur_usd}::DOUBLE, TIMESTAMPTZ '2026-12-01 10:00:00+01'), ('GBP', 1.17::DOUBLE, TIMESTAMPTZ '2026-12-01 10:00:00+01')) t(currency, rate, \"at\")) TO '{file}' (FORMAT parquet)"
    ))
    .unwrap();
}

/// The wholesaler's folder: its price list, two days of stock exports, its suppliers and its rates.
fn wholesaler(dir: &Path) {
    write(&dir.join("parts.csv"), &format!("sku;name;price;valid_from\nP-100;Bolt M8;0.12;2026-11-01\nP-200;Nut M8;0.05;2026-11-01\nP-300;{SECRET_PART};{SECRET_PRICE};2026-11-15\n"));
    write(&dir.join("exports/2026-12-01.jsonl"), "{\"sku\": \"P-100\", \"day\": \"2026-12-01\", \"count\": 120}\n{\"sku\": \"P-200\", \"day\": \"2026-12-01\", \"count\": 80}\n");
    write(&dir.join("exports/2026-12-02.jsonl"), "{\"sku\": \"P-100\", \"day\": \"2026-12-02\", \"count\": 110}\n\n{\"sku\": \"P-200\", \"day\": \"2026-12-02\", \"count\": 95}\n");
    write(&dir.join("suppliers.json"), "{\"exported\": \"2026-12-02\", \"suppliers\": [{\"code\": \"S1\", \"name\": \"Schrauben Nord\"}, {\"code\": \"S2\", \"name\": \"Mutter & Co\"}]}");
    write_rates(&dir.join("rates.parquet"), "0.95");
}

/// Runs one connector operation on a folder, as the worker does, and gives what it answered.
fn connector(folder: &Path, profile: Option<&Path>, args: &[&str]) -> Value {
    let py: Vec<String> = python().split_whitespace().map(str::to_string).collect();
    let (program, prefix) = py.split_first().unwrap();
    let mut command = Command::new(program);
    command.args(prefix).args(["-m", "sepia_connectors"]).args(args).args(["--connector", "files", "--dsn-env", "SEPIA_SOURCE_FX_TEST_DSN"]);
    if let Some(profile) = profile {
        command.arg("--profile").arg(profile);
    }
    let output = command.env("PYTHONPATH", repo().join("connectors")).env("SEPIA_SOURCE_FX_TEST_DSN", folder).output().unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    serde_json::from_str(stdout.lines().last().unwrap_or_default()).unwrap_or_else(|_| panic!("no answer: {stdout} {}", String::from_utf8_lossy(&output.stderr)))
}

fn columns_of(discovered: &Value, table: &str) -> Vec<(String, String)> {
    let (schema, name) = table.split_once('.').unwrap();
    let entity = discovered["entities"].as_array().unwrap().iter().find(|e| e["schema"] == schema && e["name"] == name).unwrap_or_else(|| panic!("no {table}: {discovered}"));
    entity["columns"].as_array().unwrap().iter().map(|c| (c["name"].as_str().unwrap().to_string(), c["type"].as_str().unwrap().to_string())).collect()
}

fn says_nothing_held(what: &str, said: &str, folder: &Path) {
    for secret in [SECRET_PART, SECRET_PRICE] {
        assert!(!said.contains(secret), "{what} quotes a value from a file: {said}");
    }
    let place = folder.to_string_lossy();
    assert!(!said.contains(place.as_ref()) && !said.contains(&place.replace('\\', "/")), "{what} says where the folder is: {said}");
}

#[test]
fn a_file_that_wont_read_says_which_file_and_line_and_never_its_values() {
    let root = scratch("broken");
    let dir = root.join("source");
    write(&dir.join("width.csv"), &format!("sku,name,price\nP-1,Bolt,1\nP-2,{SECRET_PART}\n"));
    // A quoted value spans two lines, so the bad price is on line 5, not row 3.
    write(&dir.join("value.csv"), &format!("sku,name,price\nP-1,\"two\nlines\",1.5\nP-2,Nut,2\nP-3,{SECRET_PART},x{SECRET_PRICE}\n"));
    write(&dir.join("lines.jsonl"), &format!("{{\"sku\": \"P-1\"}}\n{{\"sku\": \"{SECRET_PART}\"\n"));
    write(&dir.join("doc.json"), &format!("{{\"parts\": [{{\"sku\": \"{SECRET_PART}\"}},\n  {{\"sku\": }}]}}"));
    write(&dir.join("broken.parquet"), SECRET_PART);
    std::fs::write(dir.join("encoding.csv"), [b"sku\nP-1\n".as_slice(), b"Gr\xf6\xdfe\n"].concat()).unwrap();
    let profile = root.join("profile.yaml");
    write(&profile, "connector: fx\ntype: files\nsecurity: { level: public }\nfiles:\n  tables:\n    files.value: { files: value.csv, columns: { price: decimal } }\n");
    let out = root.join("out.parquet").to_string_lossy().to_string();
    let failed = |table: &str, profile: Option<&Path>| -> String {
        let answer = connector(&dir, profile, &["read", "--entity", table, "--out", &out]);
        assert_eq!(answer["ok"], false, "{table}: {answer}");
        let said = answer["error"].as_str().unwrap().to_string();
        says_nothing_held(table, &said, &dir);
        said
    };
    let said = failed("files.width", None);
    assert!(said.contains("`width.csv` line 3") && said.contains("2 values where the header names 3"), "{said}");
    let said = failed("files.value", Some(&profile));
    assert!(said.contains("`value.csv` line 5") && said.contains("`price`") && said.contains("price: string"), "{said}");
    let said = failed("files.lines", None);
    assert!(said.contains("`lines.jsonl` line 2"), "{said}");
    let said = failed("files.doc", None);
    assert!(said.contains("`doc.json`") && said.contains("line 2"), "{said}");
    let said = failed("files.broken", None);
    assert!(said.contains("`broken.parquet`"), "{said}");
    let said = failed("files.encoding", None);
    assert!(said.contains("`encoding.csv`") && said.contains("line 3") && said.contains("encoding: latin-1"), "{said}");

    // One broken file doesn't hide the rest of the folder: it's listed, and reading it says what's wrong.
    write(&dir.join("good.csv"), "a\n1\n");
    let discovered = connector(&dir, None, &["discover"]);
    assert_eq!(discovered["ok"], true, "{discovered}");
    assert!(!columns_of(&discovered, "files.good").is_empty());
    let sampled = connector(&dir, None, &["sample", "--out-dir", &root.join("samples").to_string_lossy(), "--limit", "10"]);
    let width = sampled["entities"].as_array().unwrap().iter().find(|e| e["name"] == "width").unwrap();
    assert!(width["error"].as_str().unwrap().contains("line 3"), "{width}");
    says_nothing_held("a sample", &sampled.to_string(), &dir);

    // A folder that isn't there says so, without saying where it was looked for.
    let gone = connector(&dir.join("not-here"), None, &["check"]);
    assert!(gone["error"].as_str().unwrap().contains("folder isn't there"), "{gone}");
    assert!(!gone.to_string().contains("not-here"), "{gone}");
    let _ = std::fs::remove_dir_all(&root);
}

/// A link inside the folder to a folder outside it: a junction on Windows, which needs no privilege, or a symlink.
fn link_outside(link: &Path, target: &Path) -> bool {
    if cfg!(windows) {
        Command::new("cmd").args(["/C", "mklink", "/J"]).arg(link).arg(target).output().is_ok_and(|o| o.status.success())
    } else {
        #[cfg(unix)]
        return std::os::unix::fs::symlink(target, link).is_ok();
        #[allow(unreachable_code)]
        false
    }
}

#[test]
fn a_file_source_never_reads_outside_its_folder() {
    let root = scratch("escape");
    let dir = root.join("source");
    let outside = root.join("outside");
    write(&dir.join("parts.csv"), "sku\nP-1\n");
    write(&outside.join("secret.csv"), &format!("sku\n{SECRET_PART}\n"));
    let out = root.join("out.parquet").to_string_lossy().to_string();
    let outside_text = outside.to_string_lossy().replace('\\', "/");
    for pattern in ["../outside/secret.csv", "parts/../../outside/*.csv", outside_text.as_str(), "/etc/passwd", "C:/Windows/win.ini", "..\\\\outside\\\\secret.csv"] {
        let profile = root.join("profile.yaml");
        write(&profile, &format!("connector: fx\ntype: files\nsecurity: {{ level: public }}\nfiles:\n  tables:\n    files.stolen: {{ files: \"{pattern}\" }}\n"));
        for op in [vec!["discover"], vec!["read", "--entity", "files.stolen", "--out", &out]] {
            let answer = connector(&dir, Some(&profile), &op);
            assert_eq!(answer["ok"], false, "{pattern}: {answer}");
            assert!(answer["error"].as_str().unwrap().contains("inside the source's folder") || answer["error"].as_str().unwrap().contains("outside the source's folder"), "{pattern}: {answer}");
            assert!(!answer.to_string().contains(SECRET_PART));
        }
    }
    // A link out of the folder is skipped: its files aren't tables, and a pattern through it matches nothing.
    if link_outside(&dir.join("door"), &outside) {
        let discovered = connector(&dir, None, &["discover"]);
        let tables: Vec<&str> = discovered["entities"].as_array().unwrap().iter().map(|e| e["name"].as_str().unwrap()).collect();
        assert_eq!(tables, ["parts"], "{discovered}");
        let profile = root.join("profile.yaml");
        write(&profile, "connector: fx\ntype: files\nsecurity: { level: public }\nfiles:\n  tables:\n    files.stolen: { files: \"door/*.csv\" }\n");
        let read = connector(&dir, Some(&profile), &["read", "--entity", "files.stolen", "--out", &out]);
        assert_eq!(read["ok"], false, "{read}");
        assert!(read["error"].as_str().unwrap().contains("no file"), "{read}");
        assert!(!read.to_string().contains(SECRET_PART), "{read}");
    } else {
        eprintln!("No link could be made here, so a link out of the folder wasn't tried.");
    }
    let _ = std::fs::remove_dir_all(&root);
}

/// A model of the wholesaler, its folder, and a store to sync it into.
struct Synced {
    name: String,
    store: String,
    model: PathBuf,
    folder: PathBuf,
    raw: PathBuf,
}

impl Synced {
    fn new(label: &str) -> Self {
        let (name, store) = store::empty(&format!("files_{label}"));
        let root = scratch(label);
        let model = root.join("model");
        write(&model.join("ontology.yaml"), ONTOLOGY);
        write(&model.join("bindings.yaml"), BINDINGS);
        write(&model.join("connectors/fx_prices.yaml"), PROFILE);
        let folder = root.join("folder");
        wholesaler(&folder);
        Self { name, store, model, folder, raw: root.join("raw") }
    }

    fn sync(&self) -> Value {
        let output = Command::new(env!("CARGO_BIN_EXE_sepia-worker"))
            .current_dir(repo())
            .arg("sync")
            .arg(&self.model)
            .args(["--store", &self.store, "--python", &python()])
            .arg("--raw")
            .arg(&self.raw)
            .env("SEPIA_SOURCE_FX_PRICES_DSN", &self.folder)
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        serde_json::from_str(stdout.lines().last().unwrap_or_default()).unwrap_or_else(|_| panic!("no verdict: {stdout} {}", String::from_utf8_lossy(&output.stderr)))
    }

    fn store(&self) -> Client {
        Client::connect(&self.store, NoTls).unwrap()
    }
}

impl Drop for Synced {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(self.model.parent().unwrap());
        store::drop(&self.name);
    }
}

#[test]
fn a_folder_syncs_on_its_own_and_a_sync_reads_again_only_what_changed() {
    let s = Synced::new("sync");
    let first = s.sync();
    assert_eq!(first["ok"], true, "{first}");
    assert!(first.get("errors").is_none(), "{first}");
    let sync = &first["sync"];
    assert_eq!(sync["sources"]["fx_prices"]["state"], "read", "{first}");
    assert_eq!(sync["sources"]["fx_prices"]["rows"], 3 + 4 + 2 + 2, "{first}");
    assert_eq!(sync["types"]["Part"]["created"], 3, "{first}");
    assert_eq!(sync["types"]["StockCount"]["created"], 4, "{first}");
    let mut store = s.store();
    let price: f64 = store.query_one("SELECT price::float8 FROM objects.\"Part\" WHERE sku = 'P-100'", &[]).unwrap().get(0);
    assert_eq!(price, 0.12);
    let at: String = store.query_one("SELECT at::text FROM objects.\"Rate\" WHERE currency = 'USD'", &[]).unwrap().get(0);
    assert!(at.starts_with("2026-12-01 09:00:00"), "{at}");

    // Nothing changed, so nothing is read.
    let unchanged = s.sync();
    assert_eq!(unchanged["ok"], true, "{unchanged}");
    assert_eq!(unchanged["sync"]["sources"]["fx_prices"]["rows"], 0, "{unchanged}");
    assert_eq!(unchanged["sync"]["changes_only"].as_array().unwrap().len(), 4, "{unchanged}");

    // A new day's export, a supplier renamed, the price list written again unchanged, and new rates: only what
    // changed is read, and the records follow.
    std::thread::sleep(std::time::Duration::from_millis(20));
    let parts = std::fs::read(s.folder.join("parts.csv")).unwrap();
    std::fs::write(s.folder.join("parts.csv"), parts).unwrap();
    write(&s.folder.join("exports/2026-12-03.jsonl"), "{\"sku\": \"P-100\", \"day\": \"2026-12-03\", \"count\": 99}\n{\"sku\": \"P-300\", \"day\": \"2026-12-03\", \"count\": 4}\n");
    write(&s.folder.join("suppliers.json"), "{\"suppliers\": [{\"code\": \"S1\", \"name\": \"Schrauben Nord GmbH\"}, {\"code\": \"S2\", \"name\": \"Mutter & Co\"}]}");
    write_rates(&s.folder.join("rates.parquet"), "0.96");
    let changed = s.sync();
    assert_eq!(changed["ok"], true, "{changed}");
    assert_eq!(changed["sync"]["sources"]["fx_prices"]["rows"], 2 + 2 + 2, "{changed}");
    assert_eq!(changed["sync"]["types"]["StockCount"]["created"], 2, "{changed}");
    assert_eq!(changed["sync"]["types"]["Supplier"]["changed"], 1, "{changed}");
    assert_eq!(changed["sync"]["types"]["Part"]["missing"], 0, "a record read by what changed isn't gone: {changed}");
    let name: String = store.query_one("SELECT name FROM objects.\"Supplier\" WHERE code = 'S1'", &[]).unwrap().get(0);
    assert_eq!(name, "Schrauben Nord GmbH");
    let counts: i64 = store.query_one("SELECT count(*) FROM objects.\"StockCount\"", &[]).unwrap().get(0);
    assert_eq!(counts, 6);

    // The price list gets a row that won't read. The source is left out, saying which file and line and never the value,
    // and what it gave before stays.
    write(&s.folder.join("parts.csv"), &format!("sku;name;price;valid_from\nP-100;Bolt M8;0.12;2026-11-01\nP-400;Washer;{SECRET_PART};2026-12-01\n"));
    let broken = s.sync();
    assert_eq!(broken["errors"][0]["code"], "read_failed", "{broken}");
    let said = broken["errors"][0]["message"].as_str().unwrap();
    assert!(said.contains("`parts.csv` line 3") && said.contains("`price`"), "{said}");
    says_nothing_held("a sync's error", &broken.to_string(), &s.folder);
    let parts: i64 = store.query_one("SELECT count(*) FROM objects.\"Part\" WHERE NOT _source_missing", &[]).unwrap().get(0);
    assert_eq!(parts, 3);
}

const SHEET_BINDINGS: &str = r#"
language: "0.1"
sources:
  fx_prices: { connector: files, timezone: UTC }
bindings:
  - object_type: Part
    from: fx_prices.files.price_list
    source_key: "Part no."
    incremental: { column: _file_modified }
    columns:
      sku: "Part no."
      name: "Name"
      price: "Price"
      valid_from: "Valid from"
"#;

/// Writes a workbook as Excel does, from its sheets' rows.
fn write_workbook(path: &Path, sheets: &Value) {
    let python = python();
    let parts: Vec<&str> = python.split_whitespace().collect();
    let mut command = Command::new(parts[0]);
    command.args(&parts[1..]).arg(repo().join("tests/fakes/workbook.py")).arg(path).stdin(std::process::Stdio::piped());
    let mut child = command.spawn().unwrap();
    child.stdin.take().unwrap().write_all(sheets.to_string().as_bytes()).unwrap();
    assert!(child.wait().unwrap().success(), "the workbook wasn't written");
}

/// A price list somebody keeps in Excel: its headings stand under a title, a price they change is on the record at the
/// next sync, a part they take out has gone, and one with a price that isn't a number leaves the records as they were.
#[test]
fn a_sheet_somebody_keeps_in_excel_keeps_its_records_up_to_date() {
    let s = Synced::new("sheet");
    let list = s.folder.join("Price list.xlsx");
    write(&s.model.join("bindings.yaml"), SHEET_BINDINGS);
    let _ = std::fs::remove_dir_all(s.model.join("connectors"));
    let title = json!(["Price list 2027", null, null, null]);
    let headings = json!(["Part no.", "Name", "Price", "Valid from"]);
    write_workbook(&list, &json!({ "Tabelle1": [title, [], headings, ["0042", "Bolt M8", 0.12, "2026-12-01"], ["0043", "Nut M8", 0.05, "2026-12-01"], ["0044", "Washer", 0.02, "2026-12-01"]] }));
    let first = s.sync();
    assert_eq!((first["ok"].as_bool(), first["sync"]["types"]["Part"]["created"].as_i64()), (Some(true), Some(3)), "{first}");
    assert_eq!(s.sync()["sync"]["sources"]["fx_prices"]["rows"], 0, "nothing changed, so nothing is read");

    // A sheet is added beside it, a price changes, and a part is taken out.
    write_workbook(&list, &json!({ "Notes": [["Ask Kim before changing"]], "Tabelle1": [title, [], headings, ["0042", "Bolt M8", 0.14, "2027-01-01"], ["0043", "Nut M8", 0.05, "2026-12-01"]] }));
    let changed = s.sync();
    let part = &changed["sync"]["types"]["Part"];
    assert_eq!((part["changed"].as_i64(), part["missing"].as_i64()), (Some(1), Some(1)), "{changed}");
    let mut store = s.store();
    let row = store.query_one("SELECT price::float8, valid_from::text FROM objects.\"Part\" WHERE sku = '0042'", &[]).unwrap();
    assert_eq!((row.get::<_, f64>(0), row.get::<_, String>(1).as_str()), (0.14, "2027-01-01"));
    let gone: bool = store.query_one("SELECT _source_missing FROM objects.\"Part\" WHERE sku = '0044'", &[]).unwrap().get(0);
    assert!(gone, "the part taken out of the sheet has gone from its source");

    // A sheet with two parts of one number, or none, can't be told apart, and saying so names no value.
    write_workbook(&list, &json!({ "Tabelle1": [title, [], ["Part no.", "Name", "Cost", "Valid from"], ["0042", SECRET_PART, 0.14, "2027-01-01"]] }));
    let broken = s.sync();
    assert!(broken["errors"][0]["message"].as_str().is_some(), "a column that's gone from the sheet is said: {broken}");
    says_nothing_held("a sync's error", &broken.to_string(), &s.folder);
    let left: i64 = store.query_one("SELECT count(*) FROM objects.\"Part\" WHERE NOT _source_missing", &[]).unwrap().get(0);
    assert_eq!(left, 2, "what it gave before stays");
}

// Onboarding a folder, and what nobody has classified.

fn http(port: u16, request: String) -> Value {
    let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream.write_all(request.as_bytes()).unwrap();
    let mut reply = String::new();
    stream.read_to_string(&mut reply).unwrap();
    serde_json::from_str(reply.split("\r\n\r\n").nth(1).unwrap_or("null")).unwrap()
}

fn post(port: u16, path: &str, body: &Value) -> Value {
    let body = body.to_string();
    http(port, format!("POST {path} HTTP/1.0\r\nHost: x\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}", body.len()))
}

fn call(name: &str, args: Value) -> Value {
    json!({ "name": name, "args": args })
}

/// A file source's columns are data nobody has classified, so they count as the highest level: a model cleared for
/// less gets none of their values, not even in an error, and what nobody reviewed is published at the top. Checking the
/// source from the browser says only whether it answers.
#[test]
fn a_file_sources_unclassified_columns_stay_at_the_top_and_no_error_carries_their_values() {
    let s = Synced::new("guard");
    let model = FakeModel::start();
    let work = s.raw.with_file_name("work");
    let worker = |args: &[&str], folder: &Path| -> Value {
        let output = Command::new(env!("CARGO_BIN_EXE_sepia-worker"))
            .current_dir(repo())
            .args(args)
            .env("SEPIA_SOURCE_FX_PRICES_DSN", folder)
            .env("SEPIA_PYTHON", python())
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        serde_json::from_str(stdout.lines().last().unwrap_or_default()).unwrap_or_else(|_| panic!("no verdict: {stdout} {}", String::from_utf8_lossy(&output.stderr)))
    };
    let onboard = |args: &[&str]| -> Value {
        let mut all = vec!["onboard"];
        all.extend_from_slice(args);
        let work_text = work.to_string_lossy().to_string();
        all.extend(["--store", &s.store, "--work", &work_text]);
        let verdict = worker(&all, &s.folder);
        assert_eq!(verdict["ok"], true, "{args:?}: {verdict}");
        verdict["onboard"].clone()
    };

    // Checking the folder from the browser: it answers, and a folder that isn't there says what to set, not where.
    let checked = worker(&["check-source", "fx_prices", "--connector", "files"], &s.folder);
    assert_eq!(checked["ok"], true, "{checked}");
    assert_eq!(checked["check"]["tables"], 5, "each file is a table without a profile: {checked}");
    let gone = s.folder.with_file_name("gone-folder");
    let missing = worker(&["check-source", "fx_prices", "--connector", "files"], &gone);
    assert_eq!(missing["errors"][0]["code"], "no_folder", "{missing}");
    assert!(!missing.to_string().contains("gone-folder"), "{missing}");

    // Onboarding the folder: each file is a table, profiled like any other source's.
    onboard(&["start", "firm", "--goal", "Track the wholesaler's prices and stock.", "--source", "fx_prices=files"]);
    let profiled = onboard(&["profile", "firm"]);
    assert_eq!(profiled["tables"], 5, "{profiled}");
    let url = format!("http://127.0.0.1:{}/v1", model.port);
    onboard(&["endpoint", "firm", "--endpoint", "fake", "--url", &url, "--model", "fake", "--runs", "external", "--highest-level", "internal"]);
    let bindings = "language: \"0.1\"\nsources:\n  fx_prices: { connector: files, timezone: UTC }\nbindings:\n  - object_type: Part\n    from: fx_prices.files.parts\n    source_key: sku\n    columns:\n      sku: sku\n      name: name\n      price: price\n";
    let ontology = "language: \"0.1\"\nlevels: [public, internal, confidential, restricted]\nobject_types:\n  Part:\n    meaning: \"Something the wholesaler sells us.\"\n    title: sku\n    properties:\n      sku: { type: string, required: true, meaning: \"Its number.\" }\n      name: { type: string, meaning: \"What it's called.\" }\n      price: { type: decimal, meaning: \"Its list price.\" }\n    security:\n      read: { level: internal }\n";
    // One row's value stops a cast, and DuckDB would quote it.
    let fails_on_a_value = bindings.replace("      name: name\n", "      name: { sql: \"CAST(CAST(name AS INTEGER) AS VARCHAR)\" }\n");
    post(
        model.port,
        "/_script",
        &json!([
            { "calls": [call("describe_table", json!({ "table": "fx_prices.files.parts" }))] },
            { "calls": [call("save_draft", json!({ "ontology": ontology, "bindings": fails_on_a_value }))] },
            { "calls": [call("try_draft", json!({}))] },
            { "calls": [call("save_draft", json!({ "ontology": ontology, "bindings": bindings }))] },
            { "calls": [call("try_draft", json!({}))] },
            { "calls": [call("finish", json!({ "summary": "The price list.", "guesses": [] }))] },
        ]),
    );
    let done = onboard(&["draft", "firm"]);
    assert_eq!(done["samples_seen"], false, "a model cleared for internal isn't cleared for what nobody classified: {done}");
    let sent = http(model.port, "GET /_requests HTTP/1.0\r\nHost: x\r\n\r\n".to_string())["chat"].to_string();
    assert!(sent.contains("files.parts"), "the model was told the tables");
    says_nothing_held("what reached the model", &sent, &s.folder);
    for held_back in ["\"top_values\"", "\"samples\""] {
        assert!(!sent.contains(held_back), "{held_back} reached a model not cleared for it");
    }

    // Nobody reviews it, so it's published at the top, and only someone cleared for that reads it.
    let out = s.raw.with_file_name("published");
    let published = onboard(&["publish", "firm", "--by", "rosa", "--out", &out.to_string_lossy()]);
    assert!(published["not_reviewed"].as_array().unwrap().iter().any(|p| p == "Part"), "{published}");
    let inputs = sepia_ontology::read_dir(&out).unwrap();
    let compiled = sepia_ontology::compile_full(&inputs).unwrap_or_else(|o| panic!("{:?}", o.errors));
    assert_eq!(compiled.ontology.object_types["Part"].security.read.level, "restricted");
}
