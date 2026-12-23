//! Possible duplicates in Decisions, and undoing a merge, against real Postgres, with a small model of ships
//! and rows written by hand, so nothing here knows the samples' businesses. Needs `docker compose up` in `deploy/`.
//!
//! The suggestions are written as the worker writes them. Vessel erp:1 and list:7 share an IMO number, and list:7 is
//! sanctioned, so it's raised to confidential. erp:3 and erp:4 have alike names. erp:3 and erp:5 share only a call sign,
//! which only confidential readers may read. Dana is an internal clerk, Rosa is cleared for everything, and chaser is
//! an agent cleared for everything.

use crate::store;
use postgres::{Client, NoTls};
use sepia_engine::{Actor, Engine, actors, dashboards};
use sepia_ontology::{Compiled, Inputs, compile_full};
use serde_json::{Value, json};

const MODEL: &str = r#"
language: "0.1"
levels: [public, internal, confidential, restricted]
object_types:
  Vessel:
    meaning: "A ship we charter or meet."
    title: name
    key_properties: [imo]
    identity:
      - [imo]
    properties:
      name: { type: string, required: true, meaning: "Its name." }
      imo: { type: string, search: exact, meaning: "Its IMO number." }
      call_sign: { type: string, search: exact, meaning: "Its radio call sign." }
      sanctioned: { type: boolean, meaning: "It's on a sanctions list." }
      flag_state: { type: string, meaning: "Where it's registered." }
      position: { type: place, meaning: "Where it was last seen." }
    security:
      read: { level: internal }
      raise:
        - when: "sanctioned == true"
          to: confidential
      properties:
        call_sign: { level: confidential }
  PortCall:
    meaning: "A ship's stop at a port."
    title: label
    key_properties: [label]
    properties:
      label: { type: string, required: true, search: semantic, meaning: "Which stop." }
    links:
      vessel:
        to: Vessel
        cardinality: one
        inverse: calls
        meaning: "The ship that stopped."
    security:
      read: { level: internal }
      raise:
        - when: "label == 'Secret call'"
          to: confidential
"#;

const DATA: &str = r#"
INSERT INTO sepia.model_versions (version, language, model) VALUES ('{version}', '0.1', '{}');
INSERT INTO sepia.syncs (version) VALUES ('{version}');
INSERT INTO objects."Vessel" (_id, _level, _first_sync, _last_change, _source, _sources, name, imo, call_sign, sanctioned, flag_state, position) VALUES
    ('erp:1', 1, 1, 1, 'erp', '{"name": "erp:1", "imo": "erp:1", "flag_state": "erp:1", "sanctioned": "erp:1", "position": "erp:1"}', 'Nordic Star', 'IMO 9100001', NULL, false, 'Norway', '59.91,10.75'),
    ('list:7', 2, 1, 1, 'list', '{"name": "list:7", "imo": "list:7", "sanctioned": "list:7", "call_sign": "list:7"}', 'Nordik Star', '9100001', 'LAXN7', true, NULL, NULL),
    ('erp:3', 1, 1, 1, 'erp', '{"name": "erp:3"}', 'Baltic Wind', NULL, 'SBWX3', false, 'Sweden', NULL),
    ('erp:4', 1, 1, 1, 'erp', '{"name": "erp:4"}', 'Baltic Wynd', NULL, NULL, false, NULL, NULL),
    ('erp:5', 1, 1, 1, 'erp', '{"name": "erp:5"}', 'Gulf Trader', NULL, 'SBWX3', false, NULL, NULL);
INSERT INTO objects."PortCall" (_id, _level, _first_sync, _last_change, label) VALUES
    ('erp:pc1', 1, 1, 1, 'Rotterdam, March'),
    ('erp:pc2', 1, 1, 1, 'Oslo, April');
INSERT INTO sepia.links (from_type, link, from_id, to_type, to_id) VALUES
    ('PortCall', 'vessel', 'erp:pc1', 'Vessel', 'list:7'),
    ('PortCall', 'vessel', 'erp:pc2', 'Vessel', 'erp:1');
INSERT INTO sepia.identity (object_type, source_id, object_id, source, first_sync, last_seen) VALUES
    ('Vessel', 'erp:1', 'erp:1', 'erp', 1, 1),
    ('Vessel', 'list:7', 'list:7', 'list', 1, 1),
    ('Vessel', 'erp:3', 'erp:3', 'erp', 1, 1),
    ('Vessel', 'erp:4', 'erp:4', 'erp', 1, 1),
    ('Vessel', 'erp:5', 'erp:5', 'erp', 1, 1);
INSERT INTO sepia.duplicates (id, object_type, a_id, b_id, score, reasons, found_sync, seen_sync) VALUES
    (1, 'Vessel', 'erp:1', 'list:7', 0.97, '[{"kind": "identifier", "property": "imo", "how": "same", "weight": 0.9}, {"kind": "name", "property": "name", "how": "similar", "alike": 0.91, "weight": 0.64}]', 1, 1),
    (2, 'Vessel', 'erp:3', 'erp:4', 0.6, '[{"kind": "name", "property": "name", "how": "similar", "alike": 0.91, "weight": 0.64}]', 1, 1),
    (3, 'Vessel', 'erp:3', 'erp:5', 0.9, '[{"kind": "identifier", "property": "call_sign", "how": "same", "weight": 0.9}]', 1, 1);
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
        let (name, dsn) = store::seeded("duplicates", &compiled.ontology, &DATA.replace("{version}", &compiled.version));
        Self { compiled, name, dsn }
    }

    fn client(&self) -> Client {
        Client::connect(&self.dsn, NoTls).unwrap()
    }

    fn engine(&self) -> Engine<'_> {
        Engine::open(&self.compiled, &self.dsn).unwrap()
    }

    fn actor(&self, e: &mut Engine<'_>, id: &str, kind: &str, level: &str) -> Actor {
        let token = actors::add(&mut self.client(), &self.compiled.ontology, id, kind, level, &[], None).unwrap();
        e.authenticate(&token).unwrap()
    }

    fn one(&self, sql: &str) -> Option<String> {
        self.client().query_opt(sql, &[]).unwrap().and_then(|r| r.get(0))
    }

    fn count(&self, sql: &str) -> i64 {
        self.client().query_one(sql, &[]).unwrap().get(0)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        store::drop(&self.name);
    }
}

struct People {
    dana: Actor,
    rosa: Actor,
    agent: Actor,
}

fn people(f: &Fixture, e: &mut Engine<'_>) -> People {
    People { dana: f.actor(e, "dana", "person", "internal"), rosa: f.actor(e, "rosa", "person", "restricted"), agent: f.actor(e, "chaser", "agent", "restricted") }
}

fn duplicates_in(e: &mut Engine<'_>, who: &Actor) -> Value {
    let reply = e.call(who, "decisions", &json!({ "kind": "duplicate" }));
    assert!(reply.get("error").is_none(), "{reply}");
    reply
}

fn merge(e: &mut Engine<'_>, who: &Actor, id: i64) -> Value {
    let reply = e.call(who, "decide_duplicate", &json!({ "id": id, "decision": "merge" }));
    assert_eq!(reply["state"], "confirmed", "{reply}");
    reply
}

#[test]
fn a_possible_duplicate_involving_a_record_the_reviewer_cant_read_isnt_shown_or_counted() {
    let f = Fixture::new();
    let mut e = f.engine();
    let p = people(&f, &mut e);

    // Rosa may read everything, so she's asked about all three.
    let rosas = duplicates_in(&mut e, &p.rosa);
    assert_eq!(rosas["kinds"]["duplicate"], 3, "{rosas}");
    let first = rosas["choices"].as_array().unwrap().iter().find(|c| c["opens"]["duplicate"] == 1).cloned().unwrap();
    assert_eq!(first["title"], "Two vessels share an imo", "{first}");
    assert_eq!(first["records"][1]["object"], "Vessel/list:7", "{first}");

    // Dana is asked only about the pair she may read in full: list:7 is above her, and erp:3 and erp:5 match only on a
    // call sign she can't read, so neither is shown, counted or hinted at.
    let danas = duplicates_in(&mut e, &p.dana);
    assert_eq!(danas["kinds"]["duplicate"], 1, "{danas}");
    assert_eq!(danas["choices"].as_array().unwrap().len(), 1);
    assert_eq!(danas["choices"][0]["opens"]["duplicate"], 2);
    let all = e.call(&p.dana, "decisions", &json!({}));
    assert_eq!(all["kinds"]["duplicate"], 1, "the badge counts the same queue: {all}");
    let said = danas.to_string() + &all.to_string();
    for hidden in ["Nordik", "list:7", "call_sign", "Gulf Trader", "erp:5"] {
        assert!(!said.contains(hidden), "{hidden} reached Dana: {said}");
    }
    // Asked for by number, the hidden ones look like ones that don't exist.
    for id in [1, 3] {
        let read = e.call(&p.dana, "duplicate", &json!({ "id": id }));
        assert_eq!(read["error"], "not_found", "{read}");
        let decided = e.call(&p.dana, "decide_duplicate", &json!({ "id": id, "decision": "reject" }));
        assert_eq!(decided["error"], "not_found", "{decided}");
    }
    assert_eq!(f.count("SELECT count(*) FROM sepia.duplicates WHERE state = 'open'"), 3, "nothing Dana couldn't read was decided");
    // Every read is in the audit log.
    assert!(f.count("SELECT count(*) FROM sepia.audit WHERE actor_id = 'dana' AND tool = 'duplicate' AND outcome = 'refused'") >= 2);
}

#[test]
fn suggestions_that_match_only_on_what_the_reviewer_cant_read_dont_make_the_queue_say_theres_more() {
    let f = Fixture::new();
    let mut e = f.engine();
    let p = people(&f, &mut e);
    // Six hundred older pairs that share only a call sign, which Dana can't read, ahead of the one she may review.
    f.client()
        .batch_execute(
            "INSERT INTO objects.\"Vessel\" (_id, _level, _first_sync, _last_change, name, call_sign, sanctioned)
                 SELECT 'gen:' || i, 1, 1, 1, 'Ship ' || i, 'CS' || (i % 600), false FROM generate_series(1, 1200) i;
             INSERT INTO sepia.duplicates (id, object_type, a_id, b_id, score, reasons, found_sync, seen_sync, found_at)
                 SELECT 100 + i, 'Vessel', 'gen:' || i, 'gen:' || (i + 600), 0.9,
                        '[{\"kind\": \"identifier\", \"property\": \"call_sign\", \"how\": \"same\", \"weight\": 0.9}]', 1, 1, now() - interval '1 day'
                 FROM generate_series(1, 600) i;",
        )
        .unwrap();
    let danas = duplicates_in(&mut e, &p.dana);
    assert_eq!(danas["kinds"]["duplicate"], 1, "{danas}");
    assert_eq!(danas["choices"][0]["opens"]["duplicate"], 2, "{danas}");
    assert!(danas.get("more").is_none(), "{danas}");
    assert!(!danas.to_string().contains("gen:"), "{danas}");
    // Rosa may read call signs, so she's asked about all of them, and told there are more than the queue holds.
    let rosas = duplicates_in(&mut e, &p.rosa);
    assert_eq!(rosas["more"], true, "{}", rosas["kinds"]);
}

#[test]
fn the_decision_view_shows_both_side_by_side_with_what_matched_and_what_merging_does() {
    let f = Fixture::new();
    let mut e = f.engine();
    let p = people(&f, &mut e);

    let view = e.call(&p.rosa, "duplicate", &json!({ "id": 1 }));
    assert!(view.get("error").is_none(), "{view}");
    assert_eq!(view["score"], 0.96, "both matches count for Rosa: {view}");
    assert_eq!(view["reasons"].as_array().unwrap().len(), 2);
    assert!(view["reasons"][0].get("weight").is_none(), "the weights stay inside: {view}");
    let compare = view["compare"].as_array().unwrap();
    let imo = compare.iter().find(|r| r["property"] == "imo").unwrap();
    assert_eq!(imo["kind"], "identifier");
    assert_eq!(imo["same"], false, "written two ways: {imo}");
    assert_eq!(imo["from_a"], "erp:1");
    assert_eq!(imo["from_b"], "list:7");
    assert_eq!(compare[0]["property"], "imo", "what matched comes first");
    // The older record stays, and a tie goes to the lower id, as when the sync joins records.
    assert_eq!(view["merge"]["keeps"], "Vessel/erp:1");
    assert_eq!(view["merge"]["folds"], "Vessel/list:7");
    assert_eq!(view["merge"]["takes"], json!(["call_sign"]));
    assert_eq!(view["merge"]["links_move"], 1, "its port call: {view}");
    assert_eq!(view["merge"]["needs"], "confidential", "the higher of the two");
    assert_eq!(view["you_can_decide"], true);

    // Dana reads the pair she may: a value she can't read is withheld, and isn't said to be the same or not.
    let view = e.call(&p.dana, "duplicate", &json!({ "id": 2 }));
    assert!(view.get("error").is_none(), "{view}");
    let call_sign = view["compare"].as_array().unwrap().iter().find(|r| r["property"] == "call_sign").unwrap();
    assert_eq!(call_sign["a"], json!({ "withheld": true }), "{call_sign}");
    assert!(call_sign.get("same").is_none());
    assert!(!view.to_string().contains("SBWX3"), "{view}");
    assert_eq!(view["merge"]["needs"], "internal");
}

#[test]
fn a_merged_record_needs_the_higher_clearance_and_its_old_id_still_finds_it() {
    let f = Fixture::new();
    let mut e = f.engine();
    let p = people(&f, &mut e);
    assert!(e.call(&p.dana, "open", &json!({ "object": "Vessel/erp:1" })).get("error").is_none());

    let merged = merge(&mut e, &p.rosa, 1);
    assert_eq!(merged["object"], "Vessel/erp:1");
    assert_eq!(merged["merged"], "Vessel/list:7");
    // erp:1 isn't sanctioned, and its own value wins, but it holds what list:7 held now, so it stays at list:7's level.
    assert_eq!(f.one("SELECT _level::text FROM objects.\"Vessel\" WHERE _id = 'erp:1'").as_deref(), Some("2"));
    assert_eq!(f.one("SELECT sanctioned::text FROM objects.\"Vessel\" WHERE _id = 'erp:1'").as_deref(), Some("false"));
    assert_eq!(f.one("SELECT call_sign FROM objects.\"Vessel\" WHERE _id = 'erp:1'").as_deref(), Some("LAXN7"));
    assert_eq!(f.count("SELECT count(*) FROM objects.\"Vessel\" WHERE _id = 'list:7'"), 0);
    // The level holds through a recalculation, as a sync would make.
    sepia_schema::apply_levels(&mut f.client(), &f.compiled.ontology, None).unwrap();
    assert_eq!(f.one("SELECT _level::text FROM objects.\"Vessel\" WHERE _id = 'erp:1'").as_deref(), Some("2"));

    // Dana, cleared for the lower level only, can read neither, by either id, nor anything list:7 held.
    for object in ["Vessel/erp:1", "Vessel/list:7"] {
        let read = e.call(&p.dana, "open", &json!({ "object": object }));
        assert_eq!(read["error"], "not_found", "{object}: {read}");
    }
    let listed = e.call(&p.dana, "query", &json!({ "type": "Vessel", "fields": ["name", "call_sign"] }));
    assert!(!listed.to_string().contains("Nordi"), "{listed}");
    assert!(!listed.to_string().contains("LAXN7"), "{listed}");

    // Rosa reads it by its old id, and its history says who merged it and when.
    let read = e.call(&p.rosa, "read", &json!({ "object": "Vessel/list:7" }));
    assert_eq!(read["object"], "Vessel/erp:1", "{read}");
    assert_eq!(read["identity"]["merges"][0]["object"], "Vessel/list:7", "{read}");
    assert_eq!(read["identity"]["merges"][0]["by"], "rosa");
    assert_eq!(read["identity"]["merges"][0]["can_undo"], true);
    let events = read["history"]["events"].as_array().unwrap();
    let merged_event = events.iter().find(|ev| ev["property"] == "merged_from").unwrap_or_else(|| panic!("{read}"));
    assert_eq!(merged_event["by"], "rosa");
    assert_eq!(merged_event["undo"]["merged"], "Vessel/list:7");
    // It's decided, so it's left the queue, and the decision is on the record.
    assert_eq!(duplicates_in(&mut e, &p.rosa)["kinds"]["duplicate"], 2);
    assert_eq!(f.one("SELECT decided_by FROM sepia.duplicates WHERE id = 1").as_deref(), Some("rosa"));
    assert_eq!(f.count("SELECT count(*) FROM sepia.audit WHERE actor_id = 'rosa' AND tool = 'decide_duplicate' AND outcome = 'ok'"), 1);
}

#[test]
fn undoing_a_merge_restores_both_records_their_links_and_sepias_own_items_at_their_own_clearance() {
    let f = Fixture::new();
    let mut e = f.engine();
    let p = people(&f, &mut e);
    // Something of Sepia's own on each, before they're merged.
    let raised = e.call(&p.rosa, "flag", &json!({ "object": "Vessel/list:7", "severity": "high", "message": "Seen dark off Malta." }));
    assert!(raised.get("error").is_none(), "{raised}");
    let flags_on = |e: &mut Engine<'_>, who: &Actor, object: &str| e.call(who, "open", &json!({ "object": object }))["flags"].to_string();

    merge(&mut e, &p.rosa, 1);
    assert!(flags_on(&mut e, &p.rosa, "Vessel/erp:1").contains("Seen dark"), "the signal follows the merged record");
    assert_eq!(f.count("SELECT count(*) FROM sepia.links WHERE from_id = 'erp:pc1' AND to_id = 'erp:1'"), 1, "its link moved");

    // An agent can't undo it, and neither can the copilot for Rosa.
    let refused = e.call(&p.agent, "undo_merge", &json!({ "object": "Vessel/erp:1", "merged": "Vessel/list:7" }));
    assert_eq!(refused["error"], "people_only", "{refused}");
    let mut copilot = p.rosa.clone();
    copilot.via = Some("copilot".to_string());
    let refused = e.call(&copilot, "undo_merge", &json!({ "object": "Vessel/erp:1", "merged": "Vessel/list:7" }));
    assert_eq!(refused["error"], "reads_only", "{refused}");

    let undone = e.call(&p.rosa, "undo_merge", &json!({ "object": "Vessel/erp:1", "merged": "Vessel/list:7" }));
    assert!(undone.get("error").is_none(), "{undone}");
    assert_eq!(undone["values_restored"], true);

    // Both records are back, with what each source said, each at its own level.
    let row = f.client().query_one("SELECT name, imo, call_sign, _level FROM objects.\"Vessel\" WHERE _id = 'list:7'", &[]).unwrap();
    assert_eq!(row.get::<_, String>(0), "Nordik Star");
    assert_eq!(row.get::<_, String>(1), "9100001");
    assert_eq!(row.get::<_, Option<String>>(2).as_deref(), Some("LAXN7"));
    assert_eq!(row.get::<_, i32>(3), 2);
    let row = f.client().query_one("SELECT name, call_sign, _level FROM objects.\"Vessel\" WHERE _id = 'erp:1'", &[]).unwrap();
    assert_eq!(row.get::<_, String>(0), "Nordic Star");
    assert_eq!(row.get::<_, Option<String>>(1), None, "the call sign only list:7 gave is taken off it");
    assert_eq!(row.get::<_, i32>(2), 1, "back at its own level");
    assert_eq!(f.count("SELECT count(*) FROM sepia.merges"), 0, "the old id is its own again");
    assert_eq!(f.one("SELECT object_id FROM sepia.identity WHERE source_id = 'list:7'").as_deref(), Some("list:7"));
    // Its links, and Sepia's own things, are on the record they were on.
    assert_eq!(f.count("SELECT count(*) FROM sepia.links WHERE from_id = 'erp:pc1' AND to_id = 'list:7'"), 1);
    assert_eq!(f.count("SELECT count(*) FROM sepia.links WHERE from_id = 'erp:pc2' AND to_id = 'erp:1'"), 1);
    assert_eq!(f.count("SELECT count(*) FROM sepia.links WHERE to_id = 'erp:1'"), 1);
    assert!(flags_on(&mut e, &p.rosa, "Vessel/list:7").contains("Seen dark"));
    assert!(!flags_on(&mut e, &p.rosa, "Vessel/erp:1").contains("Seen dark"));

    // Dana reads erp:1 again, but not list:7, and nothing of it reaches her through erp:1's history.
    assert!(e.call(&p.dana, "open", &json!({ "object": "Vessel/erp:1" })).get("error").is_none());
    assert_eq!(e.call(&p.dana, "open", &json!({ "object": "Vessel/list:7" }))["error"], "not_found");
    let history = e.call(&p.dana, "read", &json!({ "object": "Vessel/erp:1" }));
    let said = history.to_string();
    assert!(!said.contains("LAXN7") && !said.contains("Nordik") && !said.contains("list:7"), "{said}");
    let undone_event = history["history"]["events"].as_array().unwrap().iter().find(|ev| ev["property"] == "merge_undone").cloned();
    if let Some(ev) = undone_event {
        assert_eq!(ev["to"], json!({ "withheld": true }), "list:7 is above Dana: {ev}");
    }
    // Rosa sees who undid it.
    let rosas = e.call(&p.rosa, "read", &json!({ "object": "Vessel/erp:1" }));
    let ev = rosas["history"]["events"].as_array().unwrap().iter().find(|ev| ev["property"] == "merge_undone").cloned().unwrap_or_else(|| panic!("{rosas}"));
    assert_eq!(ev["by"], "rosa");
    assert_eq!(ev["to"], "list:7");
    // The pair is kept apart, and the suggestion is closed.
    assert_eq!(f.one("SELECT state FROM sepia.duplicates WHERE id = 1").as_deref(), Some("undone"));
    assert_eq!(f.count("SELECT count(*) FROM sepia.folds WHERE undone_by = 'rosa'"), 1);
    assert_eq!(sepia_schema::merges::kept_apart(&mut f.client(), "Vessel").unwrap().len(), 2);
    assert_eq!(f.count("SELECT count(*) FROM sepia.audit WHERE actor_id = 'rosa' AND tool = 'undo_merge' AND outcome = 'ok'"), 1);
}

/// What a search for `words` finds, as `Type/id`.
fn found(e: &mut Engine<'_>, who: &Actor, words: &str) -> Vec<String> {
    let reply = e.call(who, "search", &json!({ "query": words }));
    assert!(reply.get("error").is_none(), "{reply}");
    reply["results"].as_array().unwrap().iter().map(|r| r["object"].as_str().unwrap().to_string()).collect()
}

#[test]
fn a_merge_that_raises_a_vessel_takes_its_name_out_of_what_links_to_it_in_search() {
    let f = Fixture::new();
    let mut e = f.engine();
    let p = people(&f, &mut e);
    // A port call's entry holds the name of the ship that stopped, when the ship is no higher than the call.
    sepia_search::index::update(&mut f.client(), &f.compiled).unwrap();
    let before = found(&mut e, &p.dana, "Nordic");
    assert!(before.contains(&"Vessel/erp:1".to_string()) && before.contains(&"PortCall/erp:pc2".to_string()), "{before:?}");

    // Merged with the sanctioned list:7, erp:1 is confidential, and the Oslo call's entry no longer holds its name, so
    // Dana finds neither, and no count or hint of them.
    merge(&mut e, &p.rosa, 1);
    let reply = e.call(&p.dana, "search", &json!({ "query": "Nordic" }));
    assert_eq!(reply["results"], json!([]), "{reply}");
    assert!(reply.get("more").is_none(), "{reply}");
    let words: String = f.client().query_one("SELECT text FROM sepia.search WHERE object_id = 'erp:pc2'", &[]).unwrap().get(0);
    assert!(!words.contains("Nordic"), "{words}");
    // Rosa still finds the ship itself.
    assert!(found(&mut e, &p.rosa, "Nordic").contains(&"Vessel/erp:1".to_string()));

    // Undone, erp:1 is back at internal, and the Oslo call is found through its name again.
    let undone = e.call(&p.rosa, "undo_merge", &json!({ "object": "Vessel/erp:1", "merged": "Vessel/list:7" }));
    assert!(undone.get("error").is_none(), "{undone}");
    assert!(found(&mut e, &p.dana, "Nordic").contains(&"PortCall/erp:pc2".to_string()));
}

#[test]
fn a_kept_chart_is_on_the_record_each_time_and_a_merge_that_raises_a_vessel_reads_it_afresh() {
    let f = Fixture::new();
    let mut e = f.engine();
    let p = people(&f, &mut e);
    let made = dashboards::create(&mut e, &p.dana, &json!({ "title": "Ships" }));
    let board = made["id"].as_i64().unwrap_or_else(|| panic!("{made}"));
    let source = json!({ "tool": "query", "args": { "type": "Vessel", "fields": ["name"] } });
    let pinned = dashboards::pin(&mut e, &p.dana, &json!({ "dashboard": board, "title": "Our ships", "kind": "records", "source": source }));
    let widget = pinned["pinned"].as_i64().unwrap_or_else(|| panic!("{pinned}"));
    let shown = |e: &mut Engine<'_>| -> Value {
        let read = dashboards::widget(e, &p.dana, widget, None);
        assert!(read.get("error").is_none(), "{read}");
        read["result"].clone()
    };
    let kept_lines = || f.count("SELECT count(*) FROM sepia.audit WHERE actor_id = 'dana' AND tool = 'widget' AND args->>'kept' = 'true'");

    // Dana reads four ships, and again from what was kept: the second read is on the record too.
    assert_eq!(shown(&mut e)["records"].as_array().unwrap().len(), 4);
    assert_eq!(kept_lines(), 0);
    assert_eq!(shown(&mut e)["records"].as_array().unwrap().len(), 4);
    assert_eq!(kept_lines(), 1);
    let line = f.client().query_one("SELECT level, args FROM sepia.audit WHERE actor_id = 'dana' AND tool = 'widget' ORDER BY id DESC LIMIT 1", &[]).unwrap();
    assert_eq!(line.get::<_, i32>(0), 1);
    assert_eq!(line.get::<_, Value>(1)["widget"], widget);

    // Rosa merges erp:1 with the sanctioned list:7, which raises it. The chart reads afresh: three ships, and no
    // Nordic Star.
    merge(&mut e, &p.rosa, 1);
    let after = shown(&mut e);
    assert_eq!(after["records"].as_array().unwrap().len(), 3, "{after}");
    assert!(!after.to_string().contains("Nordic") && !after.to_string().contains("Nordik"), "{after}");
    assert_eq!(kept_lines(), 1, "it was read afresh, not kept");
}

#[test]
fn undoing_a_merge_counts_only_the_links_the_person_may_read() {
    let f = Fixture::new();
    let mut e = f.engine();
    let p = people(&f, &mut e);
    // Baltic Wynd stopped at Hull, and at a call that's confidential.
    f.client()
        .batch_execute(
            "INSERT INTO objects.\"PortCall\" (_id, _level, _first_sync, _last_change, label) VALUES ('erp:pc3', 2, 1, 1, 'Secret call'), ('erp:pc4', 1, 1, 1, 'Hull, May');
             INSERT INTO sepia.links (from_type, link, from_id, to_type, to_id) VALUES ('PortCall', 'vessel', 'erp:pc3', 'Vessel', 'erp:4'), ('PortCall', 'vessel', 'erp:pc4', 'Vessel', 'erp:4');",
        )
        .unwrap();
    merge(&mut e, &p.dana, 2);
    let undone = e.call(&p.dana, "undo_merge", &json!({ "object": "Vessel/erp:3", "merged": "Vessel/erp:4" }));
    assert!(undone.get("error").is_none(), "{undone}");
    // Both came back, but Dana is told of the one she may read, and nothing of the other.
    assert_eq!(f.count("SELECT count(*) FROM sepia.links WHERE to_id = 'erp:4'"), 2);
    assert_eq!(undone["links_restored"], 1, "{undone}");
    assert!(!undone.to_string().contains("pc3"), "{undone}");
}

#[test]
fn an_agent_or_the_copilot_cant_confirm_reject_or_undo() {
    let f = Fixture::new();
    let mut e = f.engine();
    let p = people(&f, &mut e);
    for decision in ["merge", "reject"] {
        let refused = e.call(&p.agent, "decide_duplicate", &json!({ "id": 1, "decision": decision }));
        assert_eq!(refused["error"], "people_only", "{refused}");
    }
    let mut copilot = p.rosa.clone();
    copilot.via = Some("copilot".to_string());
    let refused = e.call(&copilot, "decide_duplicate", &json!({ "id": 1, "decision": "merge" }));
    assert_eq!(refused["error"], "reads_only", "{refused}");
    assert_eq!(f.count("SELECT count(*) FROM sepia.duplicates WHERE state = 'open'"), 3);
    assert_eq!(f.count("SELECT count(*) FROM sepia.merges"), 0);
    // An agent isn't asked either: the queue is a person's.
    assert_eq!(e.call(&p.agent, "decisions", &json!({}))["error"], "people_only");
    assert_eq!(f.count("SELECT count(*) FROM sepia.audit WHERE actor_id = 'chaser' AND tool = 'decide_duplicate' AND outcome = 'refused'"), 2);

    // A person rejects one, and it's remembered.
    let rejected = e.call(&p.dana, "decide_duplicate", &json!({ "id": 2, "decision": "reject", "note": "Two sister ships." }));
    assert_eq!(rejected["state"], "rejected", "{rejected}");
    assert_eq!(f.one("SELECT state FROM sepia.duplicates WHERE id = 2").as_deref(), Some("rejected"));
    assert_eq!(duplicates_in(&mut e, &p.dana)["kinds"]["duplicate"], 0);
}
