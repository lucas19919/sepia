//! The screening showcase (samples/maritime/SHOWCASE.md), as close as the tests get to running its script. It takes the
//! steps of `samples/maritime/showcase/run.py` in the same order, through the engine as the same people, on its own copy
//! of the maritime sample seeded by `seed.py`: a sync, which suggests near matches across types; the analyst confirms
//! three and rejects a homonym, and screening follows the new links at once; each hit is seen at its path's clearance, so
//! internal staff see the ones through vessels and companies and not the two through a person; a goal agent on the
//! stand-in model finds the shipment no rule catches, opens one piece of work with its path, and opens nothing on a second
//! run. Every figure is checked against answers.sql. Needs the store and the sample ERP from `docker compose up` in
//! `deploy/`, and takes a few minutes, because the sync reads the real sample.

use crate::store;
use postgres::{Client, NoTls};
use sepia_engine::{Actor, Engine, actors, agents, settings};
use sepia_ontology::{Compiled, compile_full, read_dir};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Instant;

const SAMPLE_ADMIN: &str = "host=127.0.0.1 port=55441 user=erp password=erp-dev dbname=postgres";

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn python() -> String {
    std::env::var("SEPIA_PYTHON").unwrap_or_else(|_| "python".to_string())
}

/// The stand-in model, which prints its port and answers until its stdin closes.
struct StandIn(Child, u64);

impl StandIn {
    fn start() -> Self {
        let py = python();
        let parts: Vec<&str> = py.split_whitespace().collect();
        let (program, prefix) = parts.split_first().unwrap();
        let mut child = Command::new(program).args(prefix).arg(repo().join("samples/maritime/showcase/model.py")).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().expect("python runs");
        let mut line = String::new();
        BufReader::new(child.stdout.take().unwrap()).read_line(&mut line).unwrap();
        let port = serde_json::from_str::<Value>(&line).ok().and_then(|v| v["port"].as_u64()).unwrap_or_else(|| panic!("the stand-in didn't start: {line}"));
        Self(child, port)
    }
}

impl Drop for StandIn {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct World {
    name: String,
    store: String,
    erp: String,
    folder: PathBuf,
    raw: PathBuf,
}

impl World {
    fn new() -> Self {
        store::clean(SAMPLE_ADMIN);
        let (name, store) = store::empty("screening");
        let mut sample = Client::connect(SAMPLE_ADMIN, NoTls).expect("the sample ERP isn't running");
        for db in [format!("{name}_erp"), format!("{name}_lists")] {
            sample.batch_execute(&format!("DROP DATABASE IF EXISTS {db} WITH (FORCE)")).unwrap();
            sample.batch_execute(&format!("CREATE DATABASE {db}")).unwrap();
        }
        let world = Self {
            store,
            erp: format!("host=127.0.0.1 port=55441 user=erp password=erp-dev dbname={name}_erp"),
            raw: std::env::temp_dir().join(format!("{name}-raw")),
            folder: std::env::temp_dir().join(format!("{name}-lists")),
            name,
        };
        let lists = format!("host=127.0.0.1 port=55441 user=erp password=erp-dev dbname={}_lists", world.name);
        let py: Vec<String> = python().split_whitespace().map(str::to_string).collect();
        let (program, prefix) = py.split_first().unwrap();
        let seeded = Command::new(program).args(prefix).arg(repo().join("samples/maritime/seed.py")).arg("--lists-folder").arg(&world.folder).arg(&world.erp).arg(&lists).output().unwrap();
        assert!(seeded.status.success(), "the seed failed: {}", String::from_utf8_lossy(&seeded.stderr));
        world
    }

    fn sync(&self, model: &Path) -> Value {
        let output = Command::new(env!("CARGO_BIN_EXE_sepia-worker"))
            .current_dir(repo())
            .arg("sync")
            .arg(model)
            .args(["--store", &self.store, "--python", &python()])
            .arg("--raw")
            .arg(&self.raw)
            .env("SEPIA_SOURCE_ERP_DSN", format!("postgresql://erp:erp-dev@127.0.0.1:55441/{}_erp", self.name))
            .env("SEPIA_SOURCE_LISTS_DSN", self.folder.to_string_lossy().to_string())
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        let verdict: Value = serde_json::from_str(stdout.lines().last().unwrap_or_default()).unwrap_or_else(|_| panic!("no verdict: {stdout} {}", String::from_utf8_lossy(&output.stderr)));
        assert_eq!(verdict["ok"], true, "{verdict}");
        verdict["sync"].clone()
    }

    fn client(&self) -> Client {
        Client::connect(&self.store, NoTls).unwrap()
    }

    fn count(&self, sql: &str) -> i64 {
        self.client().query_one(sql, &[]).unwrap().get(0)
    }

    /// The text of answers.sql, reading this world's copy of the list.
    fn answers(&self) -> String {
        std::fs::read_to_string(repo().join("samples/maritime/answers.sql")).unwrap().replace("dbname=maritime_lists", &format!("dbname={}_lists", self.name))
    }

    /// The answer key's hits: booking, and what finding it needs.
    fn hits(&self) -> Vec<(String, String)> {
        let text = self.answers();
        let setup = &text[text.find("CREATE EXTENSION").unwrap()..text.find("-- 1. The hits").unwrap()];
        let end = text.find("ORDER BY needs, loaded;").unwrap() + "ORDER BY needs, loaded".len();
        let mut erp = Client::connect(&self.erp, NoTls).unwrap();
        erp.batch_execute(setup).unwrap();
        erp.query(&text[text.find("WITH RECURSIVE").unwrap()..end], &[]).unwrap().iter().map(|r| (r.get(0), r.get(3))).collect()
    }

    /// The first column of the query that starts at `from`, up to its semicolon.
    fn key_column(&self, from: &str) -> Vec<String> {
        let text = self.answers();
        let start = text.find(from).unwrap_or_else(|| panic!("answers.sql has no {from}"));
        let end = start + text[start..].find(';').unwrap();
        self.erp_column(&text[start..end])
    }

    fn erp_column(&self, sql: &str) -> Vec<String> {
        let mut erp = Client::connect(&self.erp, NoTls).unwrap();
        erp.query(sql, &[]).unwrap().iter().map(|r| r.get(0)).collect()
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

/// The bookings of the shipments a reader sees a sanctions hit on, through `flags`.
fn hits_seen(e: &mut Engine<'_>, reader: &Actor) -> BTreeSet<String> {
    let listed = e.call(reader, "flags", &json!({ "type": "Shipment", "rule": "touched_sanctions", "limit": 200 }));
    let flags = listed["flags"].as_array().unwrap_or_else(|| panic!("{listed}"));
    let ids: Vec<String> = flags.iter().map(|f| f["object"].as_str().unwrap().to_string()).collect();
    let read = e.call(reader, "query", &json!({ "type": "Shipment", "ids": ids.iter().map(|o| o.split_once('/').unwrap().1).collect::<Vec<_>>(), "fields": ["booking_number"], "limit": 200 }));
    read["records"].as_array().unwrap_or_else(|| panic!("{read}")).iter().map(|r| r["fields"]["booking_number"].as_str().unwrap().to_string()).collect()
}

/// How many hits a reader counts, through `flags` with counts, which must agree with the list.
fn hits_counted(e: &mut Engine<'_>, reader: &Actor) -> i64 {
    let counts = e.call(reader, "flags", &json!({ "type": "Shipment", "counts": true }));
    counts["counts"].as_array().unwrap_or_else(|| panic!("{counts}")).iter().filter(|c| c["rule"] == "touched_sanctions").map(|c| c["open"].as_i64().unwrap()).sum()
}

/// The possible matches a reader may review, by the two records' titles.
fn matches(e: &mut Engine<'_>, reader: &Actor) -> Vec<(i64, String, String)> {
    let queue = e.call(reader, "decisions", &json!({ "kind": "match", "limit": 50 }));
    queue["choices"]
        .as_array()
        .unwrap_or_else(|| panic!("{queue}"))
        .iter()
        .map(|c| (c["opens"]["match"].as_i64().unwrap(), c["records"][0]["object"].as_str().unwrap().to_string(), c["records"][1]["object"].as_str().unwrap().to_string()))
        .collect()
}

#[test]
fn the_screening_showcase_confirms_near_matches_shows_each_hit_at_its_paths_clearance_and_finds_what_no_rule_caught() {
    let started = Instant::now();
    let world = World::new();
    let model = repo().join("samples/maritime/model");
    let first = world.sync(&model);
    let compiled: Compiled = compile_full(&read_dir(&model).unwrap()).unwrap_or_else(|o| panic!("{:#?}", o.errors));
    let mut e = Engine::open(&compiled, &world.store).unwrap();
    let screening = ["screening".to_string()];

    // 1. People, the screening team and routing, in Settings.
    let token = actors::add(&mut world.client(), &compiled.ontology, "lena", "person", "restricted", &screening, None).unwrap();
    let lena = e.authenticate(&token).unwrap();
    let settle = |e: &mut Engine<'_>, change: Value| {
        let done = settings::change(e, &lena, &change);
        assert!(done.get("error").is_none(), "{change}: {done}");
        done
    };
    settle(&mut e, json!({ "do": "add_person", "id": "nadia", "level": "confidential", "compartments": screening, "password": "showcase-test-password" }));
    settle(&mut e, json!({ "do": "add_person", "id": "tom", "level": "internal", "compartments": [], "password": "showcase-test-password" }));
    settle(&mut e, json!({ "do": "add_team", "id": "screening", "name": "Screening" }));
    settle(&mut e, json!({ "do": "add_member", "id": "screening", "person": "nadia" }));
    let routed = settle(&mut e, json!({ "do": "set_routing", "rule": "Shipment.touched_sanctions", "owner_kind": "team", "owner": "screening", "due_days": 2 }));
    assert!(routed["assigned"].as_i64().unwrap() > 0, "{routed}");
    let person = |id: &str| -> Actor { actors::current(&mut world.client(), &compiled.ontology, id).unwrap() };
    let (nadia, tom) = (person("nadia"), person("tom"));

    // 2. Before: what each reader sees, against the key. The analyst sees every hit Sepia reaches without a near match;
    // internal staff see those whose path runs through no person, though the rule itself reads people.
    let key = world.hits();
    assert_eq!(key.len(), 14, "{key:?}");
    let by_name: BTreeSet<String> = key.iter().filter(|(_, needs)| needs.contains("name match")).map(|(b, _)| b.clone()).collect();
    let by_person: BTreeSet<String> = world.key_column("WITH by_person").into_iter().collect();
    assert_eq!(by_person.len(), 2, "{by_person:?}");
    let all: BTreeSet<String> = key.iter().map(|(b, _)| b.clone()).collect();
    // BLUE HERON is found by its old name with no near match, so three of the four by name wait for one.
    let blue_heron: BTreeSet<String> = world.erp_column("SELECT b.bkg_no FROM bkg_hdr b WHERE b.vsl_id = 100134 AND b.sts <> 'X' AND b.bl_dt <> '' AND to_date(b.bl_dt, 'DD/MM/YYYY') >= CURRENT_DATE - 365").into_iter().collect();
    let waiting: BTreeSet<String> = by_name.difference(&blue_heron).cloned().collect();
    assert_eq!(waiting.len(), 3, "{by_name:?}");
    let reached: BTreeSet<String> = all.difference(&waiting).cloned().collect();
    assert_eq!(hits_seen(&mut e, &nadia), reached, "the analyst's hits before");
    assert_eq!(hits_counted(&mut e, &nadia), reached.len() as i64);
    let tom_before: BTreeSet<String> = reached.difference(&by_person).cloned().collect();
    assert_eq!(hits_seen(&mut e, &tom), tom_before, "internal staff's hits before");
    assert_eq!(hits_counted(&mut e, &tom), tom_before.len() as i64, "a hit they can't see isn't counted either");
    // A hit through a vessel or a company keeps its path, which internal staff may read; the rule reads more.
    let listed = e.call(&tom, "flags", &json!({ "type": "Shipment", "rule": "touched_sanctions", "limit": 200 }));
    for flag in listed["flags"].as_array().unwrap() {
        let path = flag["path"].as_array().unwrap_or_else(|| panic!("a hit internal staff see has no path: {flag}"));
        assert!(path.iter().all(|s| !s["object"].as_str().unwrap().starts_with("Person/")), "{flag}");
    }

    // 3. The sync suggested near matches across types. The analyst sees all four; internal staff only those whose two
    // records they may read, which isn't a person.
    let suggested_at_sync: i64 = first["matches"].as_object().unwrap_or_else(|| panic!("{first}")).values().filter_map(|m| m["open"].as_i64()).sum();
    assert!(suggested_at_sync >= 4, "{first}");
    let suggested = matches(&mut e, &nadia);
    let about = |m: &[(i64, String, String)], to: &str| m.iter().find(|(_, _, t)| t == to).map(|(id, ..)| *id);
    let (thalassa, al_nour, wolkow, sokolov) = ("Company/erp:C1164", "Vessel/erp:100152", "Person/erp:5017", "Person/erp:5044");
    for to in [thalassa, al_nour, wolkow, sokolov] {
        assert!(about(&suggested, to).is_some(), "no suggestion for {to}: {suggested:?}");
    }
    let toms = matches(&mut e, &tom);
    assert!(toms.iter().all(|(_, from, to)| !from.starts_with("Person/") && !to.starts_with("Person/")), "{toms:?}");
    assert!(about(&toms, thalassa).is_some() && about(&toms, al_nour).is_some(), "{toms:?}");

    // 4. The analyst confirms three, saying why, and rejects the homonym. Screening follows each link at once.
    for (to, why) in [(thalassa, "The same company: the list misspells its name, same flag state."), (al_nour, "The list's IMO has two digits swapped and fails its check digit."), (wolkow, "Same birth date, 3 July 1968, written two ways.")] {
        let done = e.call(&nadia, "decide_match", &json!({ "id": about(&suggested, to).unwrap(), "decision": "confirm", "note": why }));
        assert_eq!(done["state"], "confirmed", "{done}");
    }
    let rejected = e.call(&nadia, "decide_match", &json!({ "id": about(&suggested, sokolov).unwrap(), "decision": "reject", "note": "Born in 1988; the listed man in 1961." }));
    assert_eq!(rejected["state"], "rejected", "{rejected}");
    assert!(matches(&mut e, &nadia).iter().all(|(_, _, to)| ![thalassa, al_nour, wolkow, sokolov].contains(&to.as_str())), "decided matches leave the queue");
    let confirmed = e.call(&nadia, "read", &json!({ "object": wolkow, "parts": ["identity"] }));
    assert_eq!(confirmed["identity"]["confirmed_matches"][0]["by"], "nadia", "{confirmed}");

    // 5. After: the analyst sees all 14, and internal staff the 12 that run through no person.
    assert_eq!(hits_seen(&mut e, &nadia), all, "the analyst's hits after");
    assert_eq!(hits_counted(&mut e, &nadia), 14);
    let tom_after: BTreeSet<String> = all.difference(&by_person).cloned().collect();
    assert_eq!(hits_seen(&mut e, &tom), tom_after, "internal staff's hits after");
    assert_eq!(hits_counted(&mut e, &tom), 12);
    // Passports are for those cleared for confidential and screening.
    // An analyst with both sees the person hits, and what makes them: Adalar, held by a listed man found by passport.
    let adalar = e.call(&nadia, "query", &json!({ "type": "Company", "ids": ["erp:C1098"], "fields": ["held_by_listed_person", "exposed"] }));
    assert_eq!(adalar["records"][0]["fields"]["held_by_listed_person"], true, "{adalar}");
    assert_eq!(adalar["records"][0]["fields"]["exposed"], true, "{adalar}");
    let kemal = e.call(&nadia, "query", &json!({ "type": "Person", "ids": ["erp:5031"], "fields": ["passport_number", "is_listed"] }));
    assert_eq!(kemal["records"][0]["fields"]["passport_number"], "U12873301", "{kemal}");
    assert!(by_person.is_subset(&hits_seen(&mut e, &nadia)));
    // One cleared for confidential without screening sees neither a passport nor a person's hits.
    settle(&mut e, json!({ "do": "add_person", "id": "carl", "level": "confidential", "compartments": [], "password": "showcase-test-password" }));
    let carl = person("carl");
    let refused = e.call(&carl, "query", &json!({ "type": "Person", "fields": ["passport_number"] }));
    assert!(refused.get("error").is_some() && !refused.to_string().contains("U12873301"), "{refused}");
    assert_eq!(hits_seen(&mut e, &carl), tom_after, "a person's hits stay with screening");
    let adalar = e.call(&carl, "query", &json!({ "type": "Company", "ids": ["erp:C1098"], "fields": ["held_by_listed_person", "exposed"] }));
    assert_eq!(adalar["records"][0]["fields"]["held_by_listed_person"], json!({ "withheld": true }), "{adalar}");
    // The routed inbox: every hit is a piece of work for the screening team, at the analyst's reach.
    let inbox = e.call(&nadia, "work", &json!({ "limit": 100 }));
    assert_eq!(inbox["total"], 14, "{inbox}");

    // 6. A goal agent on the stand-in model finds the shipment no rule catches, and opens one piece of work with its path.
    let stand_in = StandIn::start();
    settle(&mut e, json!({ "do": "add_endpoint", "id": "stand-in", "url": format!("http://127.0.0.1:{}/v1", stand_in.1), "model": "stand-in", "runs": "inside", "highest_level": "confidential", "compartments": screening }));
    let made = agents::create(&mut e, &lena, &json!({
        "id": "watcher", "task": "Find shipments exposed to sanctions that no rule caught, and open one piece of work for each with the path that shows it.",
        "level": "confidential", "compartments": screening, "trigger": { "goal": true, "every_minutes": 1440, "most_per_day": 2 }, "endpoint": "stand-in", "most_steps": 6,
    }));
    assert_eq!(made["made"], "watcher", "{made}");
    let aggregate = world.key_column("WITH exposed_owner");
    assert_eq!(aggregate.len(), 1, "{aggregate:?}");
    assert!(!all.contains(&aggregate[0]), "no rule catches it");
    let ran = agents::run_once(&mut e);
    assert_eq!(ran["handled"].as_array().unwrap().len(), 1, "{ran}");
    let found = "SELECT count(*) FROM sepia.work_items WHERE made_by = 'watcher'";
    assert_eq!(world.count(found), 1, "{ran}");
    let shipment: String = world.client().query_one("SELECT w.object FROM sepia.work_items w WHERE made_by = 'watcher'", &[]).unwrap().get(0);
    let booking: String = world.client().query_one(&format!("SELECT booking_number FROM objects.\"Shipment\" WHERE _id = '{}'", shipment.split_once('/').unwrap().1), &[]).unwrap().get(0);
    assert_eq!(booking, aggregate[0]);
    let evidence: Value = world.client().query_one("SELECT evidence FROM sepia.work_items WHERE made_by = 'watcher'", &[]).unwrap().get(0);
    assert!(evidence["reads"].as_array().unwrap().iter().any(|r| r["tool"] == "path" && r["result"].get("error").is_none()), "{evidence}");
    // A day later it runs again, finds the same, and opens nothing new.
    world.client().execute("UPDATE sepia.agents SET looked_at = now() - interval '1 day' WHERE id = 'watcher'", &[]).unwrap();
    let again = agents::run_once(&mut e);
    assert_eq!(again["handled"].as_array().unwrap().len(), 1, "{again}");
    assert_eq!(world.count(found), 1, "nothing new on a second run: {again}");
    assert_eq!(world.count("SELECT count(*) FROM sepia.work_events v JOIN sepia.work_items w ON w.id = v.item_id WHERE w.made_by = 'watcher' AND v.kind = 'note'"), 1);
    // Internal staff can't read what the agent read to find it, so they don't see its work.
    let toms_work = e.call(&tom, "work", &json!({ "owner": "all", "limit": 100 }));
    assert!(toms_work["work"].as_array().is_none_or(|i| i.iter().all(|w| w["object"] != shipment)), "{toms_work}");
    eprintln!("the screening showcase took {} s", started.elapsed().as_secs());
}
