//! Sources that join, on the maritime sample with its sanctions list as a source of its own, the list vendor's file in a
//! folder, read by the file connector: the list's entries find our vessels, companies and people by identifier across
//! the two sources, and a source that's down or has changed shape is left out while the other still syncs, its error
//! naming neither its folder nor a value from its file. Needs the store and the sample ERP from `docker compose up` in
//! `deploy/`. It seeds its own copies with `samples/maritime/seed.py`, and takes a few minutes, because every sync
//! reads the real sample.

use crate::store;
use postgres::{Client, NoTls};
use serde_json::Value;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;

const SAMPLE_ADMIN: &str = "host=127.0.0.1 port=55441 user=erp password=erp-dev dbname=postgres";

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn python() -> String {
    std::env::var("SEPIA_PYTHON").unwrap_or_else(|_| "python".to_string())
}

struct World {
    name: String,
    store: String,
    erp: String,
    lists: String,
    /// The folder holding the list's file, which the source `lists` reads.
    folder: PathBuf,
    raw: PathBuf,
}

impl World {
    fn new(label: &str) -> Self {
        store::clean(SAMPLE_ADMIN);
        let (name, store) = store::empty(&format!("sources_{label}"));
        let mut sample = Client::connect(SAMPLE_ADMIN, NoTls).expect("the sample ERP isn't running");
        for db in [format!("{name}_erp"), format!("{name}_lists")] {
            sample.batch_execute(&format!("DROP DATABASE IF EXISTS {db} WITH (FORCE)")).unwrap();
            sample.batch_execute(&format!("CREATE DATABASE {db}")).unwrap();
        }
        let world = Self {
            store,
            erp: format!("host=127.0.0.1 port=55441 user=erp password=erp-dev dbname={name}_erp"),
            lists: format!("host=127.0.0.1 port=55441 user=erp password=erp-dev dbname={name}_lists"),
            raw: std::env::temp_dir().join(format!("{name}-raw")),
            folder: std::env::temp_dir().join(format!("{name}-lists")),
            name,
        };
        let py: Vec<String> = python().split_whitespace().map(str::to_string).collect();
        let (program, prefix) = py.split_first().unwrap();
        let seeded = Command::new(program).args(prefix).arg(repo().join("samples/maritime/seed.py")).arg("--lists-folder").arg(&world.folder).arg(&world.erp).arg(&world.lists).output().unwrap();
        assert!(seeded.status.success(), "the seed failed: {}", String::from_utf8_lossy(&seeded.stderr));
        world
    }

    fn url(&self, db: &str) -> String {
        format!("postgresql://erp:erp-dev@127.0.0.1:55441/{}_{db}", self.name)
    }

    /// The list's folder, as its login.
    fn folder(&self) -> String {
        self.folder.to_string_lossy().to_string()
    }

    /// The list's file.
    fn list_file(&self) -> PathBuf {
        self.folder.join("targets.simple.csv")
    }

    /// Syncs a model, with the list's folder given, or a wrong one, and any more arguments.
    fn sync_with(&self, model: &Path, lists_folder: &str, more: &[&str]) -> Value {
        let output = Command::new(env!("CARGO_BIN_EXE_sepia-worker"))
            .current_dir(repo())
            .arg("sync")
            .arg(model)
            .args(["--store", &self.store, "--python", &python()])
            .arg("--raw")
            .arg(&self.raw)
            .args(more)
            .env("SEPIA_SOURCE_ERP_DSN", self.url("erp"))
            .env("SEPIA_SOURCE_LISTS_DSN", lists_folder)
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        serde_json::from_str(stdout.lines().last().unwrap_or_default()).unwrap_or_else(|_| panic!("no verdict: {stdout} {}", String::from_utf8_lossy(&output.stderr)))
    }

    fn sync(&self, model: &Path) -> Value {
        let verdict = self.sync_with(model, &self.folder(), &[]);
        assert_eq!(verdict["ok"], true, "{verdict}");
        assert!(verdict.get("errors").is_none(), "{verdict}");
        verdict["sync"].clone()
    }

    fn store(&self) -> Client {
        Client::connect(&self.store, NoTls).unwrap()
    }

    fn erp(&self) -> Client {
        Client::connect(&self.erp, NoTls).unwrap()
    }

    fn lists(&self) -> Client {
        Client::connect(&self.lists, NoTls).unwrap()
    }

    /// The answer key's hits, from `answers.sql` run against this world's copies: booking and what finding it needs.
    fn key(&self) -> Vec<(String, String)> {
        let text = std::fs::read_to_string(repo().join("samples/maritime/answers.sql")).unwrap().replace("dbname=maritime_lists", &format!("dbname={}_lists", self.name));
        let setup = &text[text.find("CREATE EXTENSION").unwrap()..text.find("-- 1. The hits").unwrap()];
        let end = text.find("ORDER BY needs, loaded;").unwrap() + "ORDER BY needs, loaded".len();
        let query = &text[text.find("WITH RECURSIVE").unwrap()..end];
        let mut erp = self.erp();
        erp.batch_execute(setup).unwrap();
        erp.query(query, &[]).unwrap().iter().map(|r| (r.get(0), r.get(3))).collect()
    }

    /// The bookings with an open sanctions flag.
    fn flagged(&self) -> BTreeSet<String> {
        self.store()
            .query(
                "SELECT s.booking_number FROM sepia.flags f JOIN objects.\"Shipment\" s ON s._id = f.object_id
                 WHERE f.object_type = 'Shipment' AND f.rule = 'touched_sanctions' AND f.closed_at IS NULL",
                &[],
            )
            .unwrap()
            .iter()
            .map(|r| r.get(0))
            .collect()
    }
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.raw);
        let _ = std::fs::remove_dir_all(&self.folder);
        store::drop(&self.name);
        if let Ok(mut admin) = Client::connect(SAMPLE_ADMIN, NoTls) {
            for db in ["erp", "lists"] {
                let _ = admin.batch_execute(&format!("DROP DATABASE IF EXISTS {}_{db} WITH (FORCE)", self.name));
            }
        }
    }
}

fn count(client: &mut Client, sql: &str) -> i64 {
    client.query_one(sql, &[]).unwrap().get(0)
}

fn one(client: &mut Client, sql: &str) -> Option<String> {
    client.query_opt(sql, &[]).unwrap().and_then(|r| r.get(0))
}

#[test]
fn the_list_from_its_own_source_finds_the_identifier_hits_and_a_source_thats_down_doesnt_stop_the_other() {
    let w = World::new("hits");
    let model = repo().join("samples/maritime/model");
    let first = w.sync(&model);
    assert_eq!(first["sources"]["erp"]["state"], "read", "{first}");
    assert_eq!(first["sources"]["lists"]["state"], "read", "{first}");
    assert_eq!(first["links_matching_several"], 0, "{first}");

    // Every hit that takes an identifier is found, across the two sources, and nothing outside the key is.
    let key = w.key();
    assert_eq!(key.len(), 14, "{key:?}");
    let flagged = w.flagged();
    let by_identifier: Vec<&String> = key.iter().filter(|(_, needs)| needs == "identifier").map(|(b, _)| b).collect();
    assert_eq!(by_identifier.len(), 7, "{key:?}");
    for booking in &by_identifier {
        assert!(flagged.contains(*booking), "{booking} wasn't found: {flagged:?}");
    }
    let in_key: BTreeSet<String> = key.iter().map(|(b, _)| b.clone()).collect();
    assert!(flagged.is_subset(&in_key), "false hits: {:?}", flagged.difference(&in_key).collect::<Vec<_>>());

    // The list's entry for MARLIN STAR points at our vessel with its IMO, and the entry for a company at the company
    // holding one of its identifiers.
    let mut store = w.store();
    let marlin = one(&mut store, "SELECT l.to_id FROM sepia.links l WHERE l.from_type = 'SanctionsEntry' AND l.link = 'vessel' AND l.from_id = 'lists:NK-mrl7Qp2vXa9c'");
    let ours = one(&mut store, "SELECT _id FROM objects.\"Vessel\" WHERE name = 'MARLIN STAR'");
    assert_eq!(marlin, ours, "MARLIN STAR's entry isn't linked to our vessel");
    assert_eq!(count(&mut store, "SELECT count(*) FROM sepia.links WHERE from_type = 'SanctionsEntry' AND link = 'company' AND from_id = 'lists:NK-pt5Yc3MvD8rj'"), 1);
    assert_eq!(count(&mut store, "SELECT count(*) FROM sepia.links WHERE from_type = 'SanctionsEntry' AND link = 'person' AND from_id = 'lists:NK-ka6Dr4JwN8fb'"), 1);
    // A person is matched on their passport inside the binding, and the entry holds none of their identifiers, since a
    // passport number never shows.
    assert_eq!(count(&mut store, "SELECT count(*) FROM objects.\"SanctionsEntry\" WHERE kind = 'person' AND identifiers IS NOT NULL"), 0);
    assert!(count(&mut store, "SELECT count(*) FROM objects.\"SanctionsEntry\" WHERE kind = 'person'") > 0);

    // The list is down for one sync. A new booking on MARLIN STAR, and a transfer with VELA, which isn't in our vessel
    // master, come in from the ERP all the same.
    let mut erp = w.erp();
    erp.batch_execute("INSERT INTO bkg_hdr SELECT 'BK99-00001', vsl_id, vsl_nm, cgo, qty_mt, lp, dp, fix_dt, bl_dt, dis_dt, sts, cpty_cd, frt_usd FROM bkg_hdr WHERE bkg_no = 'BK26-00732'").unwrap();
    let vela: String = w.lists().query_one("SELECT substring(identifiers FROM '[0-9]{7}') FROM os_tgt_smpl WHERE id = 'NK-vl1Sm7EqT3hw'", &[]).unwrap().get(0);
    erp.execute("INSERT INTO sts_evt VALUES ('STS-NEW', 'IMO 9000000', $1, '2026-01-05 10:00', 0, 0, 5, 'AIS')", &[&format!("IMO{vela}")]).unwrap();
    let gone = w.raw.join("folder-that-isnt-there");
    let down = w.sync_with(&model, &gone.to_string_lossy(), &[]);
    assert_eq!(down["ok"], true, "the ERP still syncs: {down}");
    assert_eq!(down["errors"][0]["code"], "source_unreachable", "{down}");
    assert_eq!(down["errors"][0]["source"], "lists", "{down}");
    assert!(!down.to_string().contains("folder-that-isnt-there"), "a source's folder must never appear in an error: {down}");
    let sync = &down["sync"];
    assert_eq!(sync["sources"]["lists"]["state"], "failed", "{down}");
    assert_eq!(sync["sources"]["erp"]["state"], "read", "{down}");
    assert_eq!(sync["types"]["Shipment"]["created"], 1, "{down}");
    assert_eq!(sync["types"]["ShipToShipTransfer"]["created"], 1, "{down}");
    assert!(sync["types"].get("SanctionsEntry").is_none(), "the list wasn't read, so its records weren't loaded: {down}");
    assert_eq!(count(&mut store, "SELECT count(*) FROM objects.\"SanctionsEntry\" WHERE _source_missing"), 0, "the list's entries aren't gone");
    assert!(w.flagged().contains("BK99-00001"), "the new booking is a hit, through the entry the store kept");
    assert!(w.flagged().is_superset(&flagged), "no hit was lost while the list was down");
    // The new transfer finds VELA's entry as the store has it, since the list wasn't there to read.
    let met = one(&mut store, "SELECT to_id FROM sepia.links WHERE from_type = 'ShipToShipTransfer' AND link = 'second_listing' AND from_id = 'erp:STS-NEW'");
    assert_eq!(met.as_deref(), Some("lists:NK-vl1Sm7EqT3hw"));
    // Each source keeps its own last sync and last problem.
    let lists_row = store.query_one("SELECT last_read IS NOT NULL, last_read < last_tried, problems->0->>'code' FROM sepia.source_syncs WHERE source = 'lists'", &[]).unwrap();
    assert!(lists_row.get::<_, bool>(0) && lists_row.get::<_, bool>(1));
    assert_eq!(lists_row.get::<_, Option<String>>(2).as_deref(), Some("source_unreachable"));
    assert_eq!(one(&mut store, "SELECT problems::text FROM sepia.source_syncs WHERE source = 'erp'"), None);

    // Reading only the list, the ERP's records stay as they are.
    let only = w.sync_with(&model, &w.folder(), &["--only", "lists"]);
    assert_eq!(only["ok"], true, "{only}");
    assert_eq!(only["sync"]["sources"]["erp"]["state"], "not_due", "{only}");
    assert!(only["sync"]["types"].get("Shipment").is_none(), "{only}");
    assert_eq!(count(&mut store, "SELECT count(*) FROM objects.\"Vessel\" WHERE _source_missing"), 0);
    assert_eq!(only["sync"]["types"]["SanctionsEntry"]["missing"], 0, "{only}");
    assert!(w.flagged().contains("BK99-00001"));
    assert_eq!(w.sync_with(&model, &w.folder(), &["--only", "nope"])["errors"][0]["code"], "unknown_source");

    // The list changes shape: today's file calls its identifiers something else. It's left out, and says which file and
    // column, without a value from the file, and the ERP still loads.
    let file = std::fs::read_to_string(w.list_file()).unwrap();
    let (header, rows) = file.split_once('\n').unwrap();
    std::fs::write(w.list_file(), format!("{}\n{rows}", header.replace("identifiers", "ids"))).unwrap();
    erp.batch_execute("UPDATE bkg_hdr SET qty_mt = qty_mt + 1 WHERE bkg_no = 'BK99-00001'").unwrap();
    let changed = w.sync_with(&model, &w.folder(), &[]);
    assert_eq!(changed["ok"], true, "{changed}");
    assert_eq!(changed["errors"][0]["source"], "lists", "{changed}");
    assert_eq!(changed["errors"][0]["code"], "read_failed", "{changed}");
    let said = changed["errors"][0]["message"].as_str().unwrap();
    assert!(said.contains("targets.simple.csv") && said.contains("`identifiers`"), "{said}");
    for value in ["MARLIN STAR", "NK-", "IMO"] {
        assert!(!said.contains(value), "a value from the file is in the error: {said}");
    }
    assert_eq!(changed["sync"]["sources"]["lists"]["state"], "failed", "{changed}");
    assert_eq!(changed["sync"]["types"]["Shipment"]["changed"], 1, "{changed}");
    assert_eq!(count(&mut store, "SELECT count(*) FROM objects.\"SanctionsEntry\" WHERE _source_missing"), 0);

    // Once it's back, both read, and the list's last problem is cleared.
    std::fs::write(w.list_file(), &file).unwrap();
    let back = w.sync(&model);
    assert_eq!(back["sources"]["lists"]["state"], "read", "{back}");
    assert_eq!(one(&mut store, "SELECT problems::text FROM sepia.source_syncs WHERE source = 'lists'"), None);
    assert!(w.flagged().is_superset(&flagged));
}
