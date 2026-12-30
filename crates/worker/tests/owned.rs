//! Types Sepia owns, on unseen and on maritime. A change adds two types no source fills: `Task`, which
//! anyone at internal works with and whose budget only a cleared senior reads, and `Memo`, which only confidential
//! readers see. Publishing the change makes their tables at once, New and Edit are actions through the guard that land
//! on each record's history and the audit log, a sync afterwards leaves their rows as they were, and rolling the model
//! back keeps them. The same types are added to both samples, so nothing here knows either business.
//!
//! The unseen test syncs the real sample, copied from the sample ERP as the mail tests copy it. Maritime's store is
//! seeded with only its model, since nothing it holds is read here. Needs the containers from `docker compose up` in
//! `deploy/`.
//!
//! Rosa looks after the model and is cleared for everything. Fiona is a senior, at confidential in the sample's
//! compartment. Clara is at internal with no compartment.

use crate::mail::{ERP_ADMIN, repo, run_worker, source};
use crate::store;
use postgres::{Client, NoTls};
use sepia_engine::{Actor, Engine, actors, manager};
use sepia_ontology::{Compiled, compile_full, read_dir};
use serde_json::{Value, json};
use std::path::PathBuf;

/// The types the change adds, written once for any model with `compartment`: they name nothing of the model they join.
fn pack(compartment: &str) -> String {
    r#"
Task:
  meaning: "A piece of work the firm keeps track of itself, which no other system holds."
  aliases: [to-do]
  title: title
  key_properties: [state, due_on]
  properties:
    title: { type: string, required: true, search: semantic, meaning: "What the work is." }
    state:
      type: enum
      required: true
      values:
        open: "Nobody has started it."
        doing: "Someone is on it."
        done: "It's finished."
      meaning: "Where the work stands."
    due_on: { type: date, meaning: "When the work is due." }
    sensitive: { type: boolean, meaning: "Only people cleared for confidential work may see it." }
    budget: { type: money, meaning: "What the work may cost." }
  functions:
    is_late:
      returns: boolean
      expression: "state != 'done' && due_on != null && due_on < today()"
      meaning: "The work isn't done, and its due date has passed."
  rules:
    late:
      kind: flag
      when: "is_late"
      severity: low
      meaning: "A piece of work is past its due date and not done."
  actions:
    new:
      meaning: "Start keeping track of a piece of work."
      use_when: "There's work to keep track of that no other system holds."
      context: []
      target: none
      params:
        title: { type: string, meaning: "What the work is." }
        state: { type: enum, values: [open, doing, done], meaning: "Where the work stands." }
        due_on: { type: date, required: false, meaning: "When the work is due." }
        sensitive: { type: boolean, required: false, meaning: "Whether only people cleared for confidential work may see it." }
      effects:
        - create: Task
          set: { title: params.title, state: params.state, due_on: params.due_on, sensitive: "params.sensitive != null ? params.sensitive : false" }
      undo: irreversible
    edit:
      meaning: "Change a piece of work. What isn't given stays as it is."
      use_when: "The work's title, state or due date has changed."
      context: [title, state, due_on]
      params:
        title: { type: string, required: false, meaning: "What the work is." }
        state: { type: enum, values: [open, doing, done], required: false, meaning: "Where the work stands." }
        due_on: { type: date, required: false, meaning: "When the work is due." }
      effects:
        - set:
            title: "params.title != null ? params.title : title"
            state: "params.state != null ? params.state : state"
            due_on: "params.due_on != null ? params.due_on : due_on"
      undo: irreversible
    set_budget:
      meaning: "Say what the work may cost."
      use_when: "The work has a budget, or its budget has changed."
      context: [title, budget]
      params:
        budget: { type: money, meaning: "What the work may cost." }
      effects:
        - set: { budget: params.budget }
      undo: irreversible
  security:
    read: { level: internal }
    raise:
      - when: "sensitive == true"
        to: confidential
    properties:
      budget: { level: confidential, compartments: [COMPARTMENT] }
    actions:
      new: { run: { level: internal }, eyes: 0 }
      edit: { run: { level: internal }, eyes: 0 }
      set_budget: { run: { level: confidential, compartments: [COMPARTMENT] }, eyes: 0 }
Memo:
  meaning: "A note the firm's seniors keep for themselves."
  title: subject
  key_properties: [subject]
  properties:
    subject: { type: string, required: true, meaning: "What the memo is about." }
  actions:
    new:
      meaning: "Write a memo."
      use_when: "A senior wants to keep a note that no other system holds."
      context: []
      target: none
      params:
        subject: { type: string, meaning: "What the memo is about." }
      effects:
        - create: Memo
          set: { subject: params.subject }
      undo: irreversible
  security:
    read: { level: confidential }
    actions:
      new: { run: { level: confidential }, eyes: 0 }
"#
    .replace("COMPARTMENT", compartment)
}

/// A second change, which only adds a type, so rolling it back leaves the first one's.
const NOTE: &str = r#"
Note:
  meaning: "A short note the firm keeps."
  title: text
  key_properties: [text]
  properties:
    text: { type: string, required: true, meaning: "What the note says." }
  actions:
    new:
      meaning: "Write a note."
      use_when: "There's something worth writing down that no other system holds."
      context: []
      target: none
      params:
        text: { type: string, meaning: "What the note says." }
      effects:
        - create: Note
          set: { text: params.text }
      undo: irreversible
  security:
    read: { level: internal }
    actions:
      new: { run: { level: internal }, eyes: 0 }
"#;

fn python() -> String {
    std::env::var("SEPIA_PYTHON").unwrap_or_else(|_| "python".to_string())
}

/// One sample's live model in a folder of the test's own, which publishing writes, and its store.
struct World {
    sample: &'static str,
    name: String,
    store: String,
    live: PathBuf,
    compartment: String,
    /// The tokens of Rosa, Fiona and Clara, so each new model's engine signs them in again.
    tokens: Vec<(String, String)>,
}

impl World {
    /// The sample's model and a store that holds it: unseen synced from its source, maritime with only its tables.
    fn new(sample: &'static str) -> Self {
        let model = repo().join(format!("samples/{sample}/model"));
        let compiled = compile_full(&read_dir(&model).unwrap()).unwrap_or_else(|o| panic!("{sample}'s model doesn't compile: {:#?}", o.errors));
        let suite = "owned".to_string();
        let (name, store) = if sample == "unseen" {
            let source = source();
            let template = store::template(&suite, &format!("{sample}\n{}\n{source}", compiled.version), |dsn| {
                let (erp_name, erp) = store::copy_at(ERP_ADMIN, "owned_erp", &source);
                let raw = std::env::temp_dir().join(format!("{erp_name}-raw"));
                run_worker("sync", &model, dsn, &["--raw", &raw.to_string_lossy()], &[("SEPIA_SOURCE_ERP_DSN", &erp)]);
                let _ = std::fs::remove_dir_all(&raw);
                store::drop_at(ERP_ADMIN, &erp_name);
            });
            store::copy(&suite, &template)
        } else {
            let data = format!(
                "INSERT INTO sepia.model_versions (version, language, model) VALUES ('{v}', '0.1', '{{}}'); INSERT INTO sepia.syncs (version) VALUES ('{v}');",
                v = compiled.version
            );
            store::seeded(&suite, &compiled.ontology, &data)
        };
        let live = std::env::temp_dir().join(format!("{name}-live"));
        let _ = std::fs::remove_dir_all(&live);
        copy_folder(&model, &live);
        let compartment = compiled.ontology.compartments[0].clone();
        let mut world = Self { sample, name, store, live, compartment, tokens: Vec::new() };
        let mut client = world.client();
        let all = vec![world.compartment.clone()];
        for (id, level, compartments) in [("rosa", "restricted", all.clone()), ("fiona", "confidential", all.clone()), ("clara", "internal", vec![])] {
            let token = actors::add(&mut client, &compiled.ontology, id, "person", level, &compartments, None).unwrap();
            world.tokens.push((id.to_string(), token));
        }
        client.execute("INSERT INTO sepia.roles (id, name, spaces) VALUES ('model', 'Looks after the model', '{build,explore}') ON CONFLICT (id) DO NOTHING", &[]).unwrap();
        client.execute("UPDATE sepia.actors SET role = 'model' WHERE id = 'rosa'", &[]).unwrap();
        world
    }

    fn client(&self) -> Client {
        Client::connect(&self.store, NoTls).unwrap()
    }

    fn worker(&self) -> manager::Worker {
        manager::Worker { program: PathBuf::from(env!("CARGO_BIN_EXE_sepia-worker")), python: Some(python()), store: self.store.clone(), model_dir: self.live.clone(), drafts_dir: Some(self.live.with_extension("drafts")) }
    }

    /// The model the live folder holds now.
    fn live_model(&self) -> Compiled {
        compile_full(&read_dir(&self.live).unwrap()).unwrap_or_else(|o| panic!("the live model doesn't compile: {:#?}", o.errors))
    }

    fn person(&self, e: &mut Engine<'_>, id: &str) -> Actor {
        let token = &self.tokens.iter().find(|(who, _)| who == id).unwrap().1;
        e.authenticate(token).unwrap()
    }

    /// Rosa adds types to the live model, reviews every part and publishes it, through the manager as Build does.
    fn add_types(&self, e: &mut Engine<'_>, types: &str) -> Value {
        let rosa = self.person(e, "rosa");
        let started = manager::start_onboarding(e, &rosa, &self.worker(), &json!({ "add_types": types }));
        let change = started["name"].as_str().unwrap_or_else(|| panic!("{started}")).to_string();
        assert_eq!((started["state"].as_str(), started["kind"].as_str()), (Some("drafted"), Some("add")), "{started}");
        let approved = manager::onboarding_step(e, &rosa, &self.worker(), &change, &json!({ "do": "approve" }));
        assert!(approved.get("error").is_none(), "{approved}");
        let published = manager::onboarding_step(e, &rosa, &self.worker(), &change, &json!({ "do": "publish" }));
        assert!(published.get("error").is_none(), "{published}");
        published
    }

    fn count(&self, sql: &str) -> i64 {
        self.client().query_one(sql, &[]).unwrap().get(0)
    }

    /// Each Task as the store holds it, every column, so a sync that touched one shows.
    fn tasks(&self) -> Vec<Value> {
        self.client().query("SELECT to_jsonb(t) FROM objects.\"Task\" t ORDER BY _id", &[]).unwrap().iter().map(|r| r.get(0)).collect()
    }
}

impl Drop for World {
    fn drop(&mut self) {
        store::drop(&self.name);
        let _ = std::fs::remove_dir_all(&self.live);
        let _ = std::fs::remove_dir_all(self.live.with_extension("drafts"));
    }
}

fn copy_folder(from: &std::path::Path, to: &std::path::Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let path = entry.path();
        if path.is_dir() {
            copy_folder(&path, &to.join(entry.file_name()));
        } else {
            std::fs::copy(&path, to.join(entry.file_name())).unwrap();
        }
    }
}

/// Runs an action, as a person at the screen does, and says it ran.
fn run(e: &mut Engine<'_>, who: &Actor, target: Value, action: &str, params: Value, key: &str) -> Value {
    let mut args = json!({ "action": action, "params": params, "reason": "Keeping track of it.", "key": key });
    for (name, value) in target.as_object().unwrap() {
        args[name] = value.clone();
    }
    let ran = e.call(who, "run_action", &args);
    assert_eq!(ran["state"], "done", "{action}: {ran}");
    ran
}

/// The object a run made, from what it says it changed.
fn made(ran: &Value) -> String {
    ran["changed"].as_array().unwrap().iter().find(|c| c["created"] == true).and_then(|c| c["object"].as_str()).unwrap_or_else(|| panic!("{ran}")).to_string()
}

/// The values of a record's history, as `read` gives them: each change of a property, by what and when.
fn history(e: &mut Engine<'_>, who: &Actor, object: &str) -> Value {
    let read = e.call(who, "read", &json!({ "object": object, "parts": ["history"] }));
    assert!(read.get("error").is_none(), "{read}");
    read["history"].clone()
}

fn table_exists(w: &World, ty: &str) -> bool {
    w.count(&format!("SELECT count(*) FROM information_schema.tables WHERE table_schema = 'objects' AND table_name = '{ty}'")) == 1
}

/// The whole of P1's story on one sample, as far as it goes without a sync.
fn publish_make_edit_and_roll_back(w: &World, sync: impl Fn(&World)) {
    let before = w.live_model();
    assert!(!table_exists(w, "Task"));

    // Publishing the change makes the types' tables at once, and the server moves to the new model without a sync.
    let published = {
        let mut e = Engine::open(&before, &w.store).unwrap();
        w.add_types(&mut e, &pack(&w.compartment))
    };
    assert_eq!(published["applied"]["owned_types"], json!(["Memo", "Task"]), "{published}");
    assert!(table_exists(w, "Task") && table_exists(w, "Memo"), "{}", w.sample);
    let live = w.live_model();
    assert!(live.ontology.object_types.contains_key("Task"));
    let latest: String = w.client().query_one("SELECT version FROM sepia.syncs ORDER BY id DESC LIMIT 1", &[]).unwrap().get(0);
    assert_eq!(latest, live.version, "the store hasn't moved to the published model");

    let mut e = Engine::open(&live, &w.store).unwrap();
    let rosa = w.person(&mut e, "rosa");
    let fiona = w.person(&mut e, "fiona");

    // New makes a record, which is on its history, the audit log and search at once.
    let ran = run(&mut e, &fiona, json!({ "type": "Task" }), "new", json!({ "title": "Renew the office lease", "state": "open", "due_on": "2020-01-31" }), "new-1");
    let task = made(&ran);
    assert!(task.starts_with("Task/sepia:"), "{task}");
    let opened = e.call(&fiona, "open", &json!({ "object": task }));
    assert_eq!(opened["properties"]["title"], "Renew the office lease", "{opened}");
    assert_eq!(opened["properties"]["state"], "open", "{opened}");
    let made_on: Value = history(&mut e, &fiona, &task);
    assert!(made_on.to_string().contains("Renew the office lease"), "{made_on}");
    let audited = w.count("SELECT count(*) FROM sepia.audit WHERE actor_id = 'fiona' AND tool = 'run_action' AND outcome = 'ok'");
    assert_eq!(audited, 1);
    let found = e.call(&fiona, "search", &json!({ "query": "office lease" }));
    assert!(found.to_string().contains(&task), "{found}");
    // Its rule sees it at once: it was due in 2020 and isn't done.
    let late = w.count(&format!("SELECT count(*) FROM sepia.flags WHERE object_type = 'Task' AND object_id = '{}' AND rule = 'late' AND closed_at IS NULL", &task[5..]));
    assert_eq!(late, 1, "the new task's rule didn't see it");

    // Edit's form starts from what the record holds now.
    let prepared = e.call(&fiona, "prepare_action", &json!({ "object": task, "action": "edit" }));
    assert_eq!(prepared["params"]["title"]["now"], "Renew the office lease", "{prepared}");
    assert_eq!(prepared["params"]["due_on"]["now"], "2020-01-31", "{prepared}");

    // Edit changes only what it's given, and that's on the history too. Done, it's no longer late.
    run(&mut e, &fiona, json!({ "object": task }), "edit", json!({ "state": "done" }), "edit-1");
    let opened = e.call(&fiona, "open", &json!({ "object": task }));
    assert_eq!((opened["properties"]["state"].as_str(), opened["properties"]["title"].as_str()), (Some("done"), Some("Renew the office lease")), "{opened}");
    let changed = history(&mut e, &fiona, &task);
    assert!(changed.to_string().contains("done"), "{changed}");
    let late = w.count(&format!("SELECT count(*) FROM sepia.flags WHERE object_type = 'Task' AND object_id = '{}' AND rule = 'late' AND closed_at IS NULL", &task[5..]));
    assert_eq!(late, 0);
    run(&mut e, &rosa, json!({ "object": task }), "set_budget", json!({ "budget": { "amount": 1200, "currency": "EUR" } }), "budget-1");
    run(&mut e, &rosa, json!({ "type": "Memo" }), "new", json!({ "subject": "Next year's plans" }), "memo-1");
    let history_rows = w.count("SELECT count(*) FROM sepia.history WHERE object_type = 'Task' AND source = 'action' AND run_id IS NOT NULL");
    assert!(history_rows >= 4, "{history_rows}");

    // A sync afterwards leaves them exactly as they were.
    let kept = w.tasks();
    sync(w);
    assert_eq!(w.tasks(), kept, "a sync changed a record Sepia owns");
    assert_eq!(w.count("SELECT count(*) FROM objects.\"Task\" WHERE _source_missing"), 0);

    // A second change adds a type, and rolling it back keeps the first change's types and every row they hold.
    drop(e);
    let mut e = Engine::open(&live, &w.store).unwrap();
    w.add_types(&mut e, NOTE);
    let with_notes = w.live_model();
    assert!(table_exists(w, "Note"));
    let mut e = Engine::open(&with_notes, &w.store).unwrap();
    let rosa = w.person(&mut e, "rosa");
    run(&mut e, &rosa, json!({ "type": "Note" }), "new", json!({ "text": "Call the landlord" }), "note-1");
    let releases: i32 = w.client().query_one("SELECT max(number) FROM sepia.model_releases", &[]).unwrap().get(0);
    let back = manager::start_onboarding(&mut e, &rosa, &w.worker(), &json!({ "roll_back": releases - 1, "reason": "Notes aren't needed." }));
    assert!(back["published"].get("error").is_none() && !back["published"].is_null(), "{back}");
    let rolled = w.live_model();
    assert_eq!(rolled.version, live.version, "it didn't roll back to the model with tasks");
    assert_eq!(w.tasks(), kept, "rolling back changed a record Sepia owns");
    assert_eq!(w.count("SELECT count(*) FROM objects.\"Note\""), 1, "rolling back dropped the rows of the type it took out");
    let mut e = Engine::open(&rolled, &w.store).unwrap();
    let fiona = w.person(&mut e, "fiona");
    let opened = e.call(&fiona, "open", &json!({ "object": task }));
    assert_eq!(opened["properties"]["state"], "done", "{opened}");
}

#[test]
fn on_unseen_a_type_sepia_owns_gets_its_table_on_publish_keeps_its_rows_through_a_sync_and_a_rollback() {
    let w = World::new("unseen");
    publish_make_edit_and_roll_back(&w, |w| {
        let source = source();
        let (erp_name, erp) = store::copy_at(ERP_ADMIN, "owned_erp", &source);
        let raw = std::env::temp_dir().join(format!("{erp_name}-raw"));
        let synced = run_worker("sync", &w.live, &w.store, &["--raw", &raw.to_string_lossy()], &[("SEPIA_SOURCE_ERP_DSN", &erp)]);
        assert!(synced["sync"]["types"].get("Task").is_none(), "{synced}");
        assert!(synced["sync"]["types"]["Customer"]["seen"].as_i64().unwrap_or(0) > 0, "{synced}");
        let _ = std::fs::remove_dir_all(&raw);
        store::drop_at(ERP_ADMIN, &erp_name);
    });
}

#[test]
fn on_maritime_a_type_sepia_owns_gets_its_table_on_publish_and_keeps_its_rows_through_a_rollback() {
    let w = World::new("maritime");
    // Maritime's source isn't read here: the store's levels, worked out again under the model, stand in for a sync.
    publish_make_edit_and_roll_back(&w, |w| {
        let mut client = w.client();
        let mut txn = client.transaction().unwrap();
        sepia_schema::apply_levels(&mut txn, &w.live_model().ontology, None).unwrap();
        txn.commit().unwrap();
    });
}

/// The guard: Clara, at internal with no compartment, never sees a task raised above her or a memo, doesn't count
/// them, and can't make, edit or open them. She works with the tasks she may read, with their budgets withheld, and
/// can't set a budget. Each refusal is on the audit log.
#[test]
fn whoever_isnt_cleared_for_a_type_sepia_owns_or_a_part_of_it_cant_see_make_or_change_it() {
    let w = World::new("maritime");
    {
        let before = w.live_model();
        let mut e = Engine::open(&before, &w.store).unwrap();
        w.add_types(&mut e, &pack(&w.compartment));
    }
    let live = w.live_model();
    let mut e = Engine::open(&live, &w.store).unwrap();
    let (rosa, clara) = (w.person(&mut e, "rosa"), w.person(&mut e, "clara"));
    let open = made(&run(&mut e, &rosa, json!({ "type": "Task" }), "new", json!({ "title": "Paint the hallway", "state": "open" }), "open-1"));
    let hidden = made(&run(&mut e, &rosa, json!({ "type": "Task" }), "new", json!({ "title": "Prepare the redundancies", "state": "open", "sensitive": true }), "hidden-1"));
    run(&mut e, &rosa, json!({ "object": open }), "set_budget", json!({ "budget": { "amount": 300, "currency": "EUR" } }), "budget-1");
    let memo = made(&run(&mut e, &rosa, json!({ "type": "Memo" }), "new", json!({ "subject": "Who stays" }), "memo-1"));

    // The task raised above her isn't shown, counted, found or opened; the one she may read is, without its budget.
    let listed = e.call(&clara, "query", &json!({ "type": "Task", "fields": ["title", "budget"] }));
    assert_eq!(listed["total"], 1, "{listed}");
    assert!(!listed.to_string().contains("redundancies") && !listed.to_string().contains(&hidden), "{listed}");
    let opened = e.call(&clara, "open", &json!({ "object": open }));
    assert_eq!(opened["properties"]["title"], "Paint the hallway", "{opened}");
    assert!(opened["properties"]["budget"].get("withheld").is_some(), "{opened}");
    assert_eq!(e.call(&clara, "open", &json!({ "object": hidden }))["error"], "not_found");
    let found = e.call(&clara, "search", &json!({ "query": "redundancies" }));
    assert!(!found.to_string().contains(&hidden), "{found}");
    // Memos are above her: not listed, opened or made.
    assert!(e.call(&clara, "query", &json!({ "type": "Memo" })).get("error").is_some());
    assert_eq!(e.call(&clara, "open", &json!({ "object": memo }))["error"], "not_found");
    let orient = e.call(&clara, "orient", &json!({}));
    assert!(!orient.to_string().contains("Memo"), "{orient}");

    // She makes and edits the tasks she may read, and can't set a budget, edit the hidden one, or write a memo.
    let hers = made(&run(&mut e, &clara, json!({ "type": "Task" }), "new", json!({ "title": "Order paint", "state": "open" }), "clara-1"));
    run(&mut e, &clara, json!({ "object": hers }), "edit", json!({ "state": "doing" }), "clara-2");
    let refused_before = w.count("SELECT count(*) FROM sepia.audit WHERE actor_id = 'clara' AND outcome = 'refused'");
    let attempts = [
        json!({ "object": open, "action": "set_budget", "params": { "budget": { "amount": 1, "currency": "EUR" } } }),
        json!({ "object": hidden, "action": "edit", "params": { "state": "done" } }),
        json!({ "type": "Memo", "action": "new", "params": { "subject": "Mine" } }),
    ];
    for (i, attempt) in attempts.iter().enumerate() {
        let mut args = attempt.clone();
        args["reason"] = json!("Trying.");
        args["key"] = json!(format!("refused-{i}"));
        let refused = e.call(&clara, "run_action", &args);
        assert!(matches!(refused["error"].as_str(), Some("unknown_action" | "unknown_type" | "not_found")), "{attempt}: {refused}");
        assert!(!refused.to_string().contains("redundancies") && !refused.to_string().contains("Who stays"), "{refused}");
    }
    let refused_after = w.count("SELECT count(*) FROM sepia.audit WHERE actor_id = 'clara' AND outcome = 'refused'");
    assert_eq!(refused_after - refused_before, 3, "each refusal is on the audit log");
    // What she may run doesn't name what she can't.
    let read = e.call(&clara, "read", &json!({ "object": open, "parts": ["actions"] }));
    assert!(!read.to_string().contains("set_budget"), "{read}");
    // Nothing she tried changed anything.
    let opened = e.call(&rosa, "open", &json!({ "object": hidden }));
    assert_eq!(opened["properties"]["state"], "open", "{opened}");
    assert_eq!(w.count("SELECT count(*) FROM objects.\"Memo\""), 1);
}

/// A change that only adds types names each new field and its kind, so Ontology can list them and approve the change
/// on its card. The guard: Clara looks after the model at internal, and a type whose fields reach above her is
/// a part she can't review, so none of its fields' names reach her.
#[test]
fn a_change_that_only_adds_names_its_fields_and_none_of_a_type_above_the_reader() {
    let w = World::new("maritime");
    let live = w.live_model();
    let mut e = Engine::open(&live, &w.store).unwrap();
    let rosa = w.person(&mut e, "rosa");
    let started = manager::start_onboarding(&mut e, &rosa, &w.worker(), &json!({ "add_types": pack(&w.compartment) }));
    let change = started["name"].as_str().unwrap_or_else(|| panic!("{started}")).to_string();
    let fields = |shown: &Value, part: &str| -> Vec<Value> {
        let part = shown["parts"].as_array().unwrap_or_else(|| panic!("{shown}")).iter().find(|p| p["part"] == part).cloned().unwrap_or_else(|| panic!("no {part}: {shown}"));
        part["lines"].as_array().unwrap().iter().filter(|l| !l["field"].is_null()).map(|l| l["field"].clone()).collect()
    };
    let hers = e.call(&rosa, "change", &json!({ "name": change }));
    assert_eq!(fields(&hers, "Memo"), [json!({ "name": "Subject", "kind": "string", "values": 0 })], "{hers}");
    let task = fields(&hers, "Task");
    assert!(task.contains(&json!({ "name": "Budget", "kind": "money", "values": 0 })), "{task:?}");

    w.client().execute("UPDATE sepia.actors SET role = 'model' WHERE id = 'clara'", &[]).unwrap();
    let clara = w.person(&mut e, "clara");
    let shown = e.call(&clara, "change", &json!({ "name": change }));
    assert!(shown.get("error").is_none(), "{shown}");
    let said = shown.to_string();
    for hidden in ["Budget", "budget", "Subject", "What the memo is about"] {
        assert!(!said.contains(hidden), "{hidden} reached a reviewer not cleared for it: {said}");
    }
}
