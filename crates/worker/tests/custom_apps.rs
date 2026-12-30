//! Apps a workspace writes: a pack saved in Sepia rather than in a folder, checked as installing it
//! would be, offered in the store beside the built-in ones, and installed as a change like any other. An installed
//! app's tabs are changed from its settings as a change in Build's Changes, published at once by someone who may manage,
//! and the model itself doesn't change. Each runs on crm and on maritime, through the manager as Build's Apps does.
//!
//! The pack is a domainless one of the test's own: visits, with a money property only confidential readers see. Rosa
//! manages Sepia, cleared for everything. Fiona looks after the model but isn't cleared for everything, so she may
//! neither save an app nor change an app's tabs. Clara is at internal, and Paul at public. Needs the containers from
//! `docker compose up` in `deploy/`.

use crate::apps::{CRM_CUSTOMERS, World, apps};
use sepia_engine::{Engine, manager};
use serde_json::{Value, json};

const VISITS_ONTOLOGY: &str = r#"
language: "0.1"
object_types:
  Visit:
    meaning: "A visit to a site, planned or done."
    title: name
    properties:
      name: { type: string, required: true, meaning: "What the visit is for." }
      due_on: { type: date, meaning: "When it should happen." }
      state:
        type: enum
        values:
          planned: "It's planned."
          done: "It happened."
        meaning: "Whether it happened."
      cost: { type: money, meaning: "What it cost." }
    actions:
      new:
        meaning: "Plan a visit."
        use_when: "Someone needs to go and see a site."
        context: []
        target: none
        params:
          name: { type: string, meaning: "What the visit is for." }
          due_on: { type: date, required: false, meaning: "When it should happen." }
        effects:
          - create: Visit
            set: { name: params.name, due_on: params.due_on, state: "'planned'" }
        undo: irreversible
      set_state:
        meaning: "Say whether the visit happened."
        use_when: "A visit was made, or is planned again."
        context: [name, state]
        params:
          state: { type: enum, values: [planned, done], meaning: "Whether it happened." }
        effects:
          - set: { state: params.state }
        undo: irreversible
    security:
      read: { level: internal }
      properties:
        cost: { level: confidential }
      actions:
        new: { run: { level: internal }, eyes: 0 }
        set_state: { run: { level: internal }, eyes: 0 }
"#;

const VISITS_APP: &str = r#"
name: Visits
icon: calendar
summary: "Visits planned and done."
entries:
  - name: visits
    label: Visits
    view: table
    type: Visit
    columns: [name, due_on, state, cost]
    filters: [state]
    actions: [new, set_state]
"#;

fn visits(app_yaml: &str) -> Value {
    json!({ "id": "visits", "ontology_yaml": VISITS_ONTOLOGY, "app_yaml": app_yaml })
}

fn columns(read: &Value) -> Vec<String> {
    let app = read["apps"].as_array().unwrap().iter().find(|a| a["app"] == "visits").unwrap_or_else(|| panic!("no visits in {read}"));
    app["entries"][0]["columns"].as_array().unwrap().iter().map(|c| c["path"].as_str().unwrap().to_string()).collect()
}

/// Saving checks the pack as an install would, and only someone who may manage apps saves one; installing it is a change
/// like any other, and its views are read at each reader's clearance as a built-in app's are. Changing its tabs from its
/// settings is a change too, refused to anyone else, and published at once leaves the model as it was.
fn a_workspace_app_is_checked_saved_installed_and_its_tabs_changed(model: &str, data: &str) {
    let w = World::new(model, data);
    let live = w.live_model();
    let mut e = Engine::open(&live, &w.store).unwrap();
    let (rosa, fiona, clara) = (w.person(&mut e, "rosa"), w.person(&mut e, "fiona"), w.person(&mut e, "clara"));

    // The guard: someone who may not manage apps can't save one, and it's on the record.
    for who in [&fiona, &clara] {
        let refused = manager::save_custom_app(&mut e, who, &w.worker(), &visits(VISITS_APP));
        assert_eq!(refused["error"], "not_an_app_manager", "{refused}");
    }
    assert_eq!(w.count("SELECT count(*) FROM sepia.audit WHERE tool = 'manager.apps.save' AND outcome = 'refused'"), 2);

    // What doesn't fit the model is refused with which view, what's missing, and how to fix it. Nothing is kept.
    let refused = manager::save_custom_app(&mut e, &rosa, &w.worker(), &visits(&VISITS_APP.replace("cost]", "costs]")));
    assert_eq!(refused["error"], "invalid_app", "{refused}");
    assert!(refused["problems"].to_string().contains("The view `visits` has the column `costs`, but Visit has no `costs`"), "{refused}");
    let refused = manager::save_custom_app(&mut e, &rosa, &w.worker(), &visits("name: Visits\nentries: ["));
    assert!(refused["message"].as_str().unwrap().contains("app.yaml isn't YAML"), "{refused}");
    let refused = manager::save_custom_app(&mut e, &rosa, &w.worker(), &json!({ "id": "crm", "ontology_yaml": VISITS_ONTOLOGY, "app_yaml": VISITS_APP }));
    assert!(refused["message"].as_str().unwrap().contains("built-in app called `crm`"), "{refused}");
    // A source's login or address, or SQL reading the database's own catalog, is refused: an app written in Sepia
    // reaches only what a person connected, as a built-in one does.
    let mut sneaky = visits(VISITS_APP);
    sneaky["bindings_yaml"] = json!("sources:\n  elsewhere: { connector: postgres, dsn: \"postgres://u:p@db/x\" }\nbindings:\n  - object_type: Visit\n    source: elsewhere\n    query: \"SELECT * FROM pg_shadow\"\n    source_key: id\n");
    let refused = manager::save_custom_app(&mut e, &rosa, &w.worker(), &sneaky);
    assert!(refused["problems"].to_string().contains("`dsn`") && refused["problems"].to_string().contains("pg_shadow"), "{refused}");
    assert_eq!(w.count("SELECT count(*) FROM sepia.packs WHERE origin <> 'builtin'"), 0);

    let saved = manager::save_custom_app(&mut e, &rosa, &w.worker(), &visits(VISITS_APP));
    assert_eq!(saved["saved"], "visits", "{saved}");
    assert_eq!(saved["checked"]["adds"], json!(["Visit"]), "{saved}");
    // It's offered in the store beside the built-in ones, marked as the workspace's own.
    let store = manager::app_store(&mut e, &rosa);
    let listed = store["apps"].as_array().unwrap();
    assert!(listed.iter().any(|a| a["app"] == "crm" && a["custom"].is_null()), "{store}");
    // Every pack is in one store, in one format: the built-in ones as their folder has them, beside the workspace's.
    assert_eq!(w.count("SELECT count(*) FROM sepia.packs WHERE origin = 'builtin' AND id = 'crm' AND files ? 'app.yaml' AND language = '0.2'"), 1);
    assert_eq!(w.count("SELECT count(*) FROM sepia.packs WHERE origin = 'workspace' AND id = 'visits' AND files ? 'ontology.yaml'"), 1);
    let ours = listed.iter().find(|a| a["app"] == "visits").unwrap_or_else(|| panic!("{store}"));
    assert_eq!((ours["name"].as_str(), ours["custom"]["created_by"].as_str(), ours["installed"].is_null()), (Some("Visits"), Some("rosa"), true), "{ours}");
    assert_eq!(ours["problems"], json!([]));

    // Installing it is a change in Build's Changes, reviewed and published like any other.
    w.change(json!({ "install_app": "visits" }));
    let live = w.live_model();
    assert!(live.ontology.object_types.contains_key("Visit"));
    let mut e = Engine::open(&live, &w.store).unwrap();
    let (rosa, fiona, clara, paul) = (w.person(&mut e, "rosa"), w.person(&mut e, "fiona"), w.person(&mut e, "clara"), w.person(&mut e, "paul"));

    // Its views are filtered by clearance exactly as a built-in app's: Fiona sees the cost, Clara doesn't, and nothing
    // says it was left out; Paul can read no visit, so for him there's no app at all.
    assert_eq!(columns(&apps(&mut e, &fiona)), ["name", "due_on", "state", "cost"]);
    let hers = apps(&mut e, &clara);
    assert_eq!(columns(&hers), ["name", "due_on", "state"]);
    assert!(!hers.to_string().contains("cost"), "{hers}");
    assert!(!apps(&mut e, &paul).to_string().contains("visits"));

    // Changing its tabs from its settings: someone who may not manage apps is refused, on the record.
    let read = manager::app_views(&mut e, &rosa, "visits");
    assert_eq!(read["types"]["Visit"]["group_by"], json!(["state"]), "{read}");
    assert!(read["app_yaml"].as_str().unwrap().contains("type: Visit"), "{read}");
    let mut views = read["views"].clone();
    views["entries"][0]["columns"] = json!(["name", "state", "cost"]);
    views["entries"][0]["view"] = json!("board");
    views["entries"][0]["group_by"] = json!("state");
    views["entries"][0]["move_action"] = json!("set_state");
    for who in [&fiona, &clara] {
        let refused = manager::edit_app_views(&mut e, who, &w.worker(), &json!({ "app": "visits", "views": views, "publish": true }));
        assert_eq!(refused["error"], "not_an_app_manager", "{refused}");
        assert_eq!(manager::app_views(&mut e, who, "visits")["error"], "not_an_app_manager");
    }
    assert_eq!(w.count("SELECT count(*) FROM sepia.audit WHERE tool = 'manager.apps.edit_views' AND outcome = 'refused'"), 2);
    // A tab naming what the model doesn't have is refused with the fix, and starts no change.
    let changes_before = w.count("SELECT count(*) FROM sepia.onboardings");
    let refused = manager::edit_app_views(&mut e, &rosa, &w.worker(), &json!({ "app": "visits", "app_yaml": read["app_yaml"].as_str().unwrap().replace("- cost", "- costs") }));
    assert!(refused["message"].as_str().unwrap().contains("The view `visits` has the column `costs`"), "{refused}");
    assert_eq!(w.count("SELECT count(*) FROM sepia.onboardings"), changes_before);

    // Rosa publishes the change at once. It's in Changes as the app's tabs, and the model's version stays.
    let version = live.version.clone();
    let made = manager::edit_app_views(&mut e, &rosa, &w.worker(), &json!({ "app": "visits", "views": views, "publish": true }));
    let name = made["name"].as_str().unwrap_or_else(|| panic!("{made}")).to_string();
    assert!(made["published"].get("error").is_none() && !made["published"].is_null(), "{made}");
    assert!(made["changes"].to_string().contains("shows `visits` as a board") && made["changes"].to_string().contains("hides `due_on` in `visits`"), "{made}");
    assert_eq!(w.live_model().version, version, "changing an app's tabs changes nothing in the model");
    let changes = e.call(&rosa, "changes", &json!({}));
    let latest = &changes["versions"][0];
    assert_eq!((latest["change"].as_str(), latest["title"].as_str()), (Some(name.as_str()), Some("Change Visits's tabs")), "{changes}");

    // Everyone reads the new tabs at once, each at their own clearance.
    let after = w.live_model();
    let mut e = Engine::open(&after, &w.store).unwrap();
    let (rosa, fiona, clara) = (w.person(&mut e, "rosa"), w.person(&mut e, "fiona"), w.person(&mut e, "clara"));
    let hers = apps(&mut e, &fiona);
    assert_eq!(columns(&hers), ["name", "state", "cost"]);
    assert_eq!(hers["apps"][0]["entries"][0]["view"], "board", "{hers}");
    let theirs = apps(&mut e, &clara);
    assert_eq!(columns(&theirs), ["name", "state"]);
    assert!(!theirs.to_string().contains("cost"), "{theirs}");

    // Saving it again, installed, checks it against the model without its earlier self, so it doesn't clash.
    let again = manager::save_custom_app(&mut e, &rosa, &w.worker(), &visits(VISITS_APP));
    assert_eq!((again["saved"].as_str(), again["installed"].as_bool()), (Some("visits"), Some(true)), "{again}");
}

#[test]
fn on_crm_a_workspace_app_is_checked_saved_installed_and_its_tabs_changed() {
    a_workspace_app_is_checked_saved_installed_and_its_tabs_changed("samples/crm", CRM_CUSTOMERS);
}

#[test]
fn on_maritime_a_workspace_app_is_checked_saved_installed_and_its_tabs_changed() {
    a_workspace_app_is_checked_saved_installed_and_its_tabs_changed("samples/maritime/model", "");
}

// Equal packs: a pack a workspace or an AI writes may bring what a built-in one does, behind three gates.

const TICKETS_ONTOLOGY: &str = r#"
language: "0.2"
object_types:
  Ticket:
    meaning: "Something a client asked the helpdesk for."
    title: subject
    properties:
      subject: { type: string, required: true, meaning: "What it's about." }
      opened: { type: boolean, meaning: "Whether the helpdesk has it." }
    actions:
      new:
        meaning: "Note a ticket."
        use_when: "A client asked for something."
        context: []
        target: none
        params:
          subject: { type: string, meaning: "What it's about." }
        effects:
          - create: Ticket
            set: { subject: params.subject }
        undo: irreversible
      raise:
        meaning: "Open the ticket in the helpdesk."
        use_when: "Someone there should work on it."
        context: [subject]
        allowed_if: "opened == null || opened == false"
        effects:
          - call: helpdesk.open_ticket
            with: { subject: subject }
        on_done:
          - set: { opened: "true" }
        undo: irreversible
    security:
      read: { level: internal }
      actions:
        new: { run: { level: internal }, eyes: 0 }
        raise: { run: { level: internal }, eyes: 0 }
"#;

const TICKETS_APP: &str = r#"
name: Tickets
icon: inbox
entries:
  - name: tickets
    label: Tickets
    view: table
    type: Ticket
    columns: [subject, opened]
    actions: [new, raise]
"#;

pub(crate) const HELPDESK: &str = r#"
connector: helpdesk
type: rest
security: { level: internal }
operations:
  open_ticket:
    params:
      subject: { type: string }
    returns:
      id: { type: string }
    idempotent: false
"#;

pub(crate) fn tickets(profile: &str) -> Value {
    json!({ "id": "tickets", "files": { "ontology.yaml": TICKETS_ONTOLOGY, "app.yaml": TICKETS_APP, "connectors/helpdesk.yaml": profile } })
}

/// The first gate: a workspace's pack may bring a system's profile, which says what the system offers and never where
/// it is or how to sign in, and each operation it brings that the model didn't have sends nothing until a person who
/// may manage apps has reviewed it. Neither an agent nor someone who may not manage apps can review one, and changing
/// the profile asks for the review again.
fn a_workspace_profile_holds_no_host_or_secret_and_its_new_writes_wait_for_a_person(model: &str, data: &str) {
    let mut w = World::new(model, data);
    let live = w.live_model();
    let mut e = Engine::open(&live, &w.store).unwrap();
    let rosa = w.person(&mut e, "rosa");
    let with_host = HELPDESK.replace("operations:", "rest: { base_url: \"https://helpdesk.example.com\", token: abc }\noperations:");
    let refused = manager::save_custom_app(&mut e, &rosa, &w.worker(), &tickets(&with_host));
    assert_eq!(refused["error"], "invalid_app", "{refused}");
    assert!(refused["problems"].to_string().contains("`rest.base_url`") && refused["problems"].to_string().contains("`rest.token`"), "{refused}");
    assert!(!refused.to_string().contains("abc") && !refused.to_string().contains("helpdesk.example.com"), "nothing the profile held is said back: {refused}");
    let saved = manager::save_custom_app(&mut e, &rosa, &w.worker(), &tickets(HELPDESK));
    assert_eq!(saved["to_review"], json!(["helpdesk.open_ticket"]), "{saved}");
    w.change(json!({ "install_app": "tickets" }));

    let live = w.live_model();
    assert!(live.profiles.contains_key("helpdesk"));
    let mut e = Engine::open(&live, &w.store).unwrap();
    let (rosa, fiona) = (w.person(&mut e, "rosa"), w.person(&mut e, "fiona"));
    let made = e.call(&rosa, "run_action", &json!({ "type": "Ticket", "action": "new", "params": { "subject": "Printer" }, "reason": "Testing.", "key": "t1" }));
    let ticket = made["changed"].as_array().and_then(|c| c.iter().find_map(|c| c["object"].as_str().filter(|o| o.starts_with("Ticket/")).map(str::to_string))).unwrap_or_else(|| panic!("{made}"));
    let raise = |key: &str| json!({ "object": ticket, "action": "raise", "reason": "Testing.", "key": key });
    let refused = e.call(&rosa, "run_action", &raise("r1"));
    assert_eq!(refused["error"], "not_reviewed", "{refused}");
    assert_eq!(w.count("SELECT count(*) FROM sepia.runs WHERE action = 'raise'"), 0, "nothing was proposed");
    assert_eq!(w.count("SELECT count(*) FROM sepia.outbox"), 0, "nothing was sent");

    // Only a person who may manage apps, as themselves, reviews it.
    let review = json!({ "id": "tickets", "operations": ["helpdesk.open_ticket"] });
    assert_eq!(manager::review_operations(&mut e, &fiona, &review)["error"], "not_an_app_manager");
    w.add_person("bot", "restricted", &live.ontology.compartments);
    w.client().execute("UPDATE sepia.actors SET kind = 'agent' WHERE id = 'bot'", &[]).unwrap();
    let bot = w.person(&mut e, "bot");
    assert_eq!(manager::review_operations(&mut e, &bot, &review)["error"], "people_only");
    assert_eq!(e.call(&rosa, "run_action", &raise("r2"))["error"], "not_reviewed");
    let reviewed = manager::review_operations(&mut e, &rosa, &review);
    assert_eq!(reviewed["waiting"], json!([]), "{reviewed}");
    assert_eq!(w.count("SELECT count(*) FROM sepia.audit WHERE tool = 'manager.apps.review' AND outcome = 'ok'"), 1);
    let went = e.call(&rosa, "run_action", &raise("r3"));
    assert!(went.get("error").is_none(), "{went}");
    assert_eq!(w.count("SELECT count(*) FROM sepia.outbox"), 1, "it goes to the outbox, as any write to another system does");

    // Saving its profile changed asks for a review again; saving it as it was keeps the review.
    let again = manager::save_custom_app(&mut e, &rosa, &w.worker(), &tickets(HELPDESK));
    assert_eq!(again["to_review"], json!([]), "{again}");
    let changed = manager::save_custom_app(&mut e, &rosa, &w.worker(), &tickets(&HELPDESK.replace("idempotent: false", "idempotent: true")));
    assert_eq!(changed["to_review"], json!(["helpdesk.open_ticket"]), "{changed}");
    assert_eq!(w.count("SELECT count(*) FROM sepia.packs WHERE id = 'tickets' AND reviewed_operations = '{}'::jsonb"), 1);
}

#[test]
fn on_crm_a_workspace_profile_holds_no_host_or_secret_and_its_new_writes_wait_for_a_person() {
    a_workspace_profile_holds_no_host_or_secret_and_its_new_writes_wait_for_a_person("samples/crm", CRM_CUSTOMERS);
}

#[test]
fn on_maritime_a_workspace_profile_holds_no_host_or_secret_and_its_new_writes_wait_for_a_person() {
    a_workspace_profile_holds_no_host_or_secret_and_its_new_writes_wait_for_a_person("samples/maritime/model", "");
}

/// Changes of apps made from the same version all go in, whichever is published first: each is worked out again over
/// what's live by then, and what was approved of it stays approved. Two changes of one app's tabs don't, since each says
/// what all of them become.
fn apps_asked_for_at_once_all_go_in(model: &str, data: &str) {
    let w = World::new(model, data);
    let live = w.live_model();
    let mut e = Engine::open(&live, &w.store).unwrap();
    let rosa = w.person(&mut e, "rosa");
    let tickets = json!({ "id": "tickets", "files": { "ontology.yaml": TICKETS_ONTOLOGY, "app.yaml": TICKETS_APP, "connectors/helpdesk.yaml": HELPDESK } });
    for pack in [&visits(VISITS_APP), &tickets] {
        assert!(manager::save_custom_app(&mut e, &rosa, &w.worker(), pack).get("error").is_none());
    }
    let step = |e: &mut Engine<'_>, change: &Value, what: &str| manager::onboarding_step(e, &rosa, &w.worker(), change["name"].as_str().unwrap_or_else(|| panic!("{change}")), &json!({ "do": what }));
    let made: Vec<Value> = ["visits", "tickets"].map(|app| manager::start_onboarding(&mut e, &rosa, &w.worker(), &json!({ "install_app": app }))).into();
    for change in &made {
        assert!(step(&mut e, change, "approve").get("error").is_none());
    }
    for change in &made {
        let published = step(&mut e, change, "publish");
        assert!(published.get("error").is_none(), "{published}");
    }
    let live = w.live_model();
    assert!(["Visit", "Ticket"].iter().all(|t| live.ontology.object_types.contains_key(*t)));
    // Ticket was approved before Visit was there, and still is: nothing of it is raised to the top.
    let review: Value = serde_json::from_str(&std::fs::read_to_string(w.live.join("review.json")).unwrap()).unwrap();
    assert_eq!(review["not_reviewed_so_raised_to_the_top"].as_array().unwrap().iter().filter(|p| ["Visit", "Ticket"].iter().any(|t| *p == t)).count(), 0, "{review}");

    // The same for its tabs and taking the other out, and a second change of the same tabs says so.
    let mut e = Engine::open(&live, &w.store).unwrap();
    let renamed = |e: &mut Engine<'_>, label: &str| manager::edit_app_views(e, &rosa, &w.worker(), &json!({ "app": "visits", "app_yaml": VISITS_APP.replace("label: Visits", &format!("label: {label}")) }));
    let (ours, theirs) = (renamed(&mut e, "Trips"), renamed(&mut e, "Calls"));
    let gone = manager::start_onboarding(&mut e, &rosa, &w.worker(), &json!({ "uninstall_app": "tickets" }));
    for change in [&gone, &ours] {
        let published = step(&mut e, change, "publish");
        assert!(published.get("error").is_none(), "{published}");
    }
    let refused = step(&mut e, &theirs, "publish");
    assert!(refused["message"].as_str().unwrap_or_default().contains("Someone else changed this app"), "{refused}");
    let live = w.live_model();
    assert!(!live.ontology.object_types.contains_key("Ticket"));
    let mut e = Engine::open(&live, &w.store).unwrap();
    let shown = apps(&mut e, &rosa);
    assert_eq!(shown["apps"].as_array().unwrap().iter().find(|a| a["app"] == "visits").unwrap()["entries"][0]["label"], "Trips", "{shown}");
}

#[test]
fn on_crm_apps_asked_for_at_once_all_go_in() {
    apps_asked_for_at_once_all_go_in("samples/crm", CRM_CUSTOMERS);
}

#[test]
fn on_maritime_apps_asked_for_at_once_all_go_in() {
    apps_asked_for_at_once_all_go_in("samples/maritime/model", "");
}

/// An installed app is updated to its pack's newer version, as a change like any other: what the firm changed itself
/// stays, and so do its records. Nobody who may not manage apps sees that there's one or makes it, an update that lets
/// anyone see more waits for someone to look at it whoever asks, and so does one that sends something nobody reviewed.
fn an_installed_app_is_updated_and_keeps_what_was_changed(model: &str, data: &str) {
    let w = World::new(model, data);
    let live = w.live_model();
    let mut e = Engine::open(&live, &w.store).unwrap();
    let rosa = w.person(&mut e, "rosa");
    let pack = |ontology: &str, app: &str, profile: &str| json!({ "id": "tickets", "files": { "ontology.yaml": ontology, "app.yaml": app, "connectors/helpdesk.yaml": profile } });
    let save = |e: &mut Engine<'_>, who: &sepia_engine::Actor, body: &Value| {
        let saved = manager::save_custom_app(e, who, &w.worker(), body);
        assert_eq!(saved["saved"], "tickets", "{saved}");
        saved
    };
    let listed = |e: &mut Engine<'_>, who: &sepia_engine::Actor| -> Value { manager::app_store(e, who)["apps"].as_array().unwrap().iter().find(|a| a["app"] == "tickets").cloned().unwrap() };
    let ontology = TICKETS_ONTOLOGY.replace("    actions:\n      new:\n        meaning: \"Note", "      cost: { type: money, meaning: \"What it cost.\" }\n    actions:\n      new:\n        meaning: \"Note").replace("      read: { level: internal }\n", "      read: { level: internal }\n      properties: { cost: { level: confidential } }\n");
    save(&mut e, &rosa, &pack(&ontology, TICKETS_APP, HELPDESK));
    w.change(json!({ "install_app": "tickets" }));

    // A ticket, the firm's own name for the tab, and the operation reviewed.
    let live = w.live_model();
    let mut e = Engine::open(&live, &w.store).unwrap();
    let (rosa, fiona) = (w.person(&mut e, "rosa"), w.person(&mut e, "fiona"));
    let made = e.call(&rosa, "run_action", &json!({ "type": "Ticket", "action": "new", "params": { "subject": "Printer" }, "reason": "Testing.", "key": "t1" }));
    let ticket = made["changed"].as_array().and_then(|c| c.iter().find_map(|c| c["object"].as_str().filter(|o| o.starts_with("Ticket/")).map(str::to_string))).unwrap_or_else(|| panic!("{made}"));
    assert!(manager::review_operations(&mut e, &rosa, &json!({ "id": "tickets", "operations": ["helpdesk.open_ticket"] })).get("error").is_none());
    let renamed = manager::edit_app_views(&mut e, &rosa, &w.worker(), &json!({ "app": "tickets", "publish": true, "app_yaml": TICKETS_APP.replace("label: Tickets", "label: Our tickets") }));
    assert!(renamed["published"].get("error").is_none() && renamed["published"].is_object(), "{renamed}");
    assert_eq!(listed(&mut e, &rosa)["update"], Value::Null, "a change of its tabs is no update");
    let nothing = manager::start_onboarding(&mut e, &rosa, &w.worker(), &json!({ "update_app": "tickets" }));
    assert!(nothing["message"].as_str().unwrap_or_default().contains("up to date already"), "{nothing}");

    // Its new version has a field and an operation more.
    let ontology2 = ontology.replace("      opened: { type: boolean", "      priority: { type: string, meaning: \"How soon.\" }\n      opened: { type: boolean");
    let app2 = TICKETS_APP.replace("name: Tickets\n", "name: Tickets\nversion: 2\n").replace("[subject, opened]", "[subject, priority, opened]");
    let helpdesk2 = HELPDESK.replace("operations:\n", "operations:\n  close_ticket:\n    params:\n      id: { type: string }\n    returns:\n      id: { type: string }\n    idempotent: true\n");
    save(&mut e, &rosa, &pack(&ontology2, &app2, &helpdesk2));
    assert_eq!(listed(&mut e, &rosa)["update"], json!({ "from": 1, "to": 2 }));
    // The guard: someone who may not manage apps isn't told of it, and can't make it.
    assert_eq!(manager::app_store(&mut e, &fiona)["error"], "not_an_app_manager");
    let refused = manager::start_onboarding(&mut e, &fiona, &w.worker(), &json!({ "update_app": "tickets", "publish": true }));
    assert_eq!(refused["error"], "not_an_app_manager", "{refused}");

    // What it could already send stays reviewed, and what it adds waits in Changes until a person has looked at it.
    let raise = json!({ "object": ticket, "action": "raise", "reason": "Testing.", "key": "r1" });
    assert_eq!(e.call(&rosa, "run_action", &raise)["state"], "pending");
    let updated = manager::start_onboarding(&mut e, &rosa, &w.worker(), &json!({ "update_app": "tickets", "publish": true }));
    assert!(updated.get("error").is_none() && updated.get("published").is_none(), "{updated}");
    let waiting = e.call(&rosa, "change", &json!({ "name": updated["name"] }));
    assert_eq!((waiting["installs_pack"].as_str(), &waiting["writes_to_review"]), (Some("tickets"), &json!(["helpdesk.close_ticket"])), "{waiting}");
    assert!(manager::review_operations(&mut e, &rosa, &json!({ "id": "tickets", "operations": ["helpdesk.close_ticket"] })).get("error").is_none());
    for step in ["approve", "publish"] {
        let done = manager::onboarding_step(&mut e, &rosa, &w.worker(), updated["name"].as_str().unwrap(), &json!({ "do": step }));
        assert!(done.get("error").is_none(), "{done}");
    }
    let live = w.live_model();
    let mut e = Engine::open(&live, &w.store).unwrap();
    let rosa = w.person(&mut e, "rosa");
    assert!(live.ontology.object_types["Ticket"].properties.contains_key("priority"));
    let shown = apps(&mut e, &rosa);
    let tickets = shown["apps"].as_array().unwrap().iter().find(|a| a["app"] == "tickets").unwrap_or_else(|| panic!("{shown}"));
    assert_eq!(tickets["entries"][0]["label"], "Our tickets", "{tickets}");
    assert_eq!(tickets["entries"][0]["columns"].as_array().unwrap().iter().map(|c| c["path"].as_str().unwrap()).collect::<Vec<_>>(), ["subject", "priority", "opened"]);
    let opened = e.call(&rosa, "open", &json!({ "object": ticket }));
    assert_eq!((opened["properties"]["subject"].as_str(), &opened["properties"]["priority"]), (Some("Printer"), &Value::Null), "{opened}");
    assert_eq!(listed(&mut e, &rosa)["update"], Value::Null);
    let titled = e.call(&rosa, "change", &json!({ "name": updated["name"] }));
    assert_eq!(titled["title"], "Update Tickets", "{titled}");

    // A version that lets more people see the cost isn't published at once, whoever asks: it waits in Changes.
    let ontology3 = ontology2.replace("cost: { level: confidential }", "cost: { level: internal }");
    let app3 = app2.replace("version: 2", "version: 3");
    save(&mut e, &rosa, &pack(&ontology3, &app3, &helpdesk2));
    let waits = manager::start_onboarding(&mut e, &rosa, &w.worker(), &json!({ "update_app": "tickets", "publish": true }));
    assert_eq!((waits["lowers"].as_i64(), waits.get("published")), (Some(1), None), "{waits}");
    assert_eq!(w.live_model().ontology.object_types["Ticket"].security.properties["cost"].level, "confidential");
    assert_eq!(listed(&mut e, &rosa)["in_review"], waits["name"]);
    let name = waits["name"].as_str().unwrap();
    // Published once someone approved it.
    for step in ["approve", "publish"] {
        let done = manager::onboarding_step(&mut e, &rosa, &w.worker(), name, &json!({ "do": step }));
        assert!(done.get("error").is_none(), "{done}");
    }
    let live = w.live_model();
    assert_eq!(live.ontology.object_types["Ticket"].security.properties["cost"].level, "internal");

    // One that makes a field another kind of value is refused, since the records there hold the old kind.
    let mut e = Engine::open(&live, &w.store).unwrap();
    let rosa = w.person(&mut e, "rosa");
    save(&mut e, &rosa, &pack(&ontology3.replace("priority: { type: string", "priority: { type: integer"), &app3.replace("version: 3", "version: 4"), &helpdesk2));
    let refused = manager::start_onboarding(&mut e, &rosa, &w.worker(), &json!({ "update_app": "tickets", "publish": true }));
    assert!(refused["message"].as_str().unwrap_or_default().contains("changes Ticket's `priority` from one kind of value to another"), "{refused}");
    // An earlier version is no update.
    save(&mut e, &rosa, &pack(&ontology2, &app2, &helpdesk2));
    assert_eq!(listed(&mut e, &rosa)["update"], Value::Null);

    // Rolled back, it can be updated again from what it was.
    save(&mut e, &rosa, &pack(&ontology3, &app3, &helpdesk2));
    let releases: i32 = w.client().query_one("SELECT max(number) FROM sepia.model_releases", &[]).unwrap().get(0);
    let back = manager::start_onboarding(&mut e, &rosa, &w.worker(), &json!({ "roll_back": releases - 1, "reason": "Not yet." }));
    assert!(back["published"].get("error").is_none() && !back["published"].is_null(), "{back}");
    let live = w.live_model();
    let mut e = Engine::open(&live, &w.store).unwrap();
    let rosa = w.person(&mut e, "rosa");
    assert_eq!(live.ontology.object_types["Ticket"].security.properties["cost"].level, "confidential");
    assert_eq!(listed(&mut e, &rosa)["update"], json!({ "from": 2, "to": 3 }));
    assert_eq!(w.count("SELECT count(*) FROM objects.\"Ticket\""), 1);
}

#[test]
fn on_crm_an_installed_app_is_updated_and_keeps_what_was_changed() {
    an_installed_app_is_updated_and_keeps_what_was_changed("samples/crm", CRM_CUSTOMERS);
}

#[test]
fn on_maritime_an_installed_app_is_updated_and_keeps_what_was_changed() {
    an_installed_app_is_updated_and_keeps_what_was_changed("samples/maritime/model", "");
}

const TEAMS_ONTOLOGY: &str = r#"
language: "0.2"
object_types:
  TeamSize:
    meaning: "How many people a team has."
    title: team
    properties:
      team: { type: string, required: true, meaning: "The team." }
      people: { type: integer, meaning: "How many people are in it." }
    security:
      read: { level: internal }
"#;

const TEAMS_APP: &str = "name: Teams\nicon: users\nentries:\n  - { name: teams, label: Teams, view: table, type: TeamSize, columns: [team, people] }\n";

/// The HR system holds nothing that may be kept below confidential. The binding names the office's own source, which
/// has no floor, and reads a step that reads HR.
const TEAMS_BINDINGS: &str = r#"
language: "0.2"
sources:
  hr: { connector: postgres, security: { level: confidential } }
  office: { connector: postgres }
bindings:
  - object_type: TeamSize
    source: office
    query: "SELECT * FROM transforms.team_sizes"
    source_key: team
    columns:
      team: team
      people: people
"#;

fn teams(release: &str) -> Value {
    let transforms = format!("transforms:\n  - name: team_sizes\n    inputs: [hr.public.people]\n    sql: \"SELECT team, count(*) AS people FROM hr.public.people GROUP BY team\"\n{release}");
    json!({ "id": "teams", "files": { "ontology.yaml": TEAMS_ONTOLOGY, "app.yaml": TEAMS_APP, "bindings.yaml": TEAMS_BINDINGS, "transforms.yaml": transforms } })
}

/// The second gate: a workspace's pack may stage its sources in a `transforms.yaml`, which fills no type less protected
/// than the sources its steps read, whichever source its binding names, unless a step releases what it makes to a lower
/// level, as a count is. Installed, its steps join the model's, and the version keeps them for a rollback.
fn a_workspace_transform_fills_nothing_below_its_sources_floor_unless_released(model: &str, data: &str) {
    let w = World::new(model, data);
    let live = w.live_model();
    let mut e = Engine::open(&live, &w.store).unwrap();
    let rosa = w.person(&mut e, "rosa");
    let refused = manager::save_custom_app(&mut e, &rosa, &w.worker(), &teams(""));
    assert_eq!(refused["error"], "invalid_app", "{refused}");
    let said = refused["problems"].to_string();
    assert!(said.contains("TeamSize's `team` is filled from the transform `team_sizes`") && said.contains("the source `hr`") && said.contains("release: internal"), "{refused}");
    assert_eq!(w.count("SELECT count(*) FROM sepia.packs WHERE id = 'teams'"), 0);
    let saved = manager::save_custom_app(&mut e, &rosa, &w.worker(), &teams("    release: internal\n"));
    assert_eq!(saved["saved"], "teams", "{saved}");
    w.change(json!({ "install_app": "teams" }));
    let staged = std::fs::read_to_string(w.live.join("transforms.yaml")).unwrap();
    assert!(staged.contains("team_sizes") && staged.contains("release: internal"), "{staged}");
    let review: Value = serde_json::from_str(&std::fs::read_to_string(w.live.join("review.json")).unwrap()).unwrap();
    assert!(review["transforms"].as_str().is_some_and(|t| t.contains("team_sizes")), "the version keeps its transforms, for a rollback");
}

#[test]
fn on_crm_a_workspace_transform_fills_nothing_below_its_sources_floor_unless_released() {
    a_workspace_transform_fills_nothing_below_its_sources_floor_unless_released("samples/crm", CRM_CUSTOMERS);
}

#[test]
fn on_maritime_a_workspace_transform_fills_nothing_below_its_sources_floor_unless_released() {
    a_workspace_transform_fills_nothing_below_its_sources_floor_unless_released("samples/maritime/model", "");
}

/// The third gate: a workspace's pack may bring templates, which are named and sized as a built-in pack's are, filled
/// in the worker's sandbox, and can't load another file or reach into how a value is made. The worker renders them as
/// it does a built-in pack's, an e-invoice checked against its schema.
#[test]
fn a_workspace_template_stays_in_the_sandbox() {
    let w = World::new("samples/maritime/model", "");
    let live = w.live_model();
    let mut e = Engine::open(&live, &w.store).unwrap();
    let rosa = w.person(&mut e, "rosa");
    let with = |name: &str, text: &str| {
        let mut body = visits(VISITS_APP);
        body["files"] = json!({ format!("templates/{name}"): text });
        body
    };
    for (name, text, says) in [
        ("visit.html", "<p>{{ doc.name.__class__.__mro__ }}</p>", "reaches into `__`"),
        ("visit.html", "{% include '/etc/passwd' %}", "says `include`"),
        ("visit.html", "{% import 'x.html' as x %}", "says `import`"),
        ("Visit Report.html", "<p>{{ doc.name }}</p>", "isn't named as a template is"),
        ("visit.exe", "MZ", "isn't named as a template is"),
    ] {
        let refused = manager::save_custom_app(&mut e, &rosa, &w.worker(), &with(name, text));
        assert_eq!(refused["error"], "invalid_app", "{name}: {refused}");
        assert!(refused["problems"].to_string().contains(says), "{name}: {refused}");
    }
    let big = with("visit.html", &"x".repeat(300 * 1024));
    assert!(manager::save_custom_app(&mut e, &rosa, &w.worker(), &big)["problems"].to_string().contains("larger than 256 KB"));
    assert_eq!(w.count("SELECT count(*) FROM sepia.packs WHERE id = 'visits'"), 0);
    let saved = manager::save_custom_app(&mut e, &rosa, &w.worker(), &with("visit.html", "<p>{{ doc.name }}</p>{% for l in doc.lines %}{{ l.name }}{% endfor %}"));
    assert_eq!(saved["saved"], "visits", "{saved}");
    assert_eq!(w.count("SELECT count(*) FROM sepia.packs WHERE id = 'visits' AND files ? 'templates/visit.html'"), 1);
}

/// An AI reads how to write a pack, saves the example and tries it before anyone installs it. Only someone cleared for
/// everything may, and nothing is left behind.
fn the_example_pack_is_saved_and_tried(model: &str, data: &str) {
    let w = World::new(model, data);
    let live = w.live_model();
    let mut e = Engine::open(&live, &w.store).unwrap();
    e.worker = Some(w.worker());
    let (rosa, fiona, clara) = (w.person(&mut e, "rosa"), w.person(&mut e, "fiona"), w.person(&mut e, "clara"));
    assert_eq!(e.call(&clara, "pack_reference", &json!({}))["error"], "not_a_model_manager");
    let read = e.call(&rosa, "pack_reference", &json!({}));
    assert!(read["guide"].as_str().is_some_and(|g| g.contains("test_pack")) && read["sections"].as_array().is_some_and(|s| s.len() > 10), "{read}");
    assert!(e.call(&rosa, "pack_reference", &json!({ "section": "functions" }))["text"].as_str().is_some_and(|t| t.contains("over")));
    assert_eq!(e.call(&rosa, "pack_reference", &json!({ "section": "Recipes" }))["error"], "no_such_section");

    let saved = e.call(&rosa, "save_pack", &json!({ "id": "visits", "files": read["example"] }));
    assert_eq!(saved["saved"], "visits", "{saved}");
    assert_eq!(e.call(&clara, "test_pack", &json!({ "app": "visits" }))["error"], "not_a_model_manager");
    assert_eq!(e.call(&fiona, "test_pack", &json!({ "app": "visits" }))["error"], "not_cleared_for_everything");
    assert_eq!(e.call(&rosa, "test_pack", &json!({ "app": "nothing" }))["error"], "no_such_app");
    let tried = e.call(&rosa, "test_pack", &json!({ "app": "visits" }));
    assert_eq!((&tried["ok"], &tried["records"]["Visit"]["made_up"]), (&json!(true), &json!(true)), "{tried}");
    assert_eq!((tried["formulas"].as_array().unwrap().len(), tried["rules"].as_array().unwrap().len(), tried["screens"].as_array().unwrap().len()), (4, 1, 4), "{tried}");
    assert_eq!(w.count("SELECT count(*) FROM sepia.onboardings"), 0, "testing drafts nothing");
    assert_eq!(w.count("SELECT count(*) FROM information_schema.tables WHERE table_name = 'Visit'"), 0, "and leaves no table");
}

#[test]
fn on_crm_the_example_pack_is_saved_and_tried() {
    the_example_pack_is_saved_and_tried("samples/crm", CRM_CUSTOMERS);
}

#[test]
fn on_maritime_the_example_pack_is_saved_and_tried() {
    the_example_pack_is_saved_and_tried("samples/maritime/model", "");
}

/// A pack that reads a source is tried on its rows: what's empty, the same everywhere or not there is said, and no
/// value of the source is.
#[test]
fn a_pack_that_reads_a_source_is_tried_on_its_rows() {
    let w = World::new("samples/unseen/model", "");
    let (erp_name, erp) = crate::store::copy_at(crate::mail::ERP_ADMIN, "tryout_erp", &crate::mail::source());
    let tried = |column: &str| -> Value {
        let ontology = r#"
language: "0.2"
object_types:
  Account:
    meaning: "How much a customer matters."
    title: name
    security: { read: { level: restricted, compartments: [finance] } }
    properties:
      name: { type: string, required: true, meaning: "Who it is." }
      town: { type: string, meaning: "Where they are." }
    links:
      customer: { to: Customer, cardinality: one, inverse: account, meaning: "The customer." }
    functions:
      orders: { returns: integer, meaning: "How many orders they placed.", expression: "size(customer.orders)" }
      same: { returns: integer, meaning: "Nothing yet.", expression: "orders - orders" }
      nothing: { returns: string, meaning: "Nothing yet.", expression: "town == 'nowhere' ? name : null" }
"#;
        let files = json!({
            "ontology.yaml": ontology,
            "app.yaml": "name: Accounts\nicon: users\nsummary: \"Customers that matter.\"\nentries:\n  - { name: accounts, label: Accounts, view: table, type: Account, columns: [name, orders], sort: { by: orders, descending: true } }\n",
            "bindings.yaml": format!("bindings:\n  - object_type: Account\n    from: erp.public.kd_st\n    source_key: kdnr\n    columns: {{ name: nm1, town: {column} }}\n    links: {{ customer: {{ column: kdnr }} }}\n"),
        });
        w.client()
            .execute("INSERT INTO sepia.packs (id, origin, name, language, files) VALUES ('accounts', 'ai', 'Accounts', '0.2', $1) ON CONFLICT (id) DO UPDATE SET files = EXCLUDED.files", &[&files])
            .unwrap();
        let worker = w.worker();
        let out = std::process::Command::new(&worker.program)
            .current_dir(crate::mail::repo())
            .env("SEPIA_SOURCE_ERP_DSN", &erp)
            .args(["onboard", "try-app", "accounts", "--store", &w.store, "--from", &w.live.to_string_lossy(), "--work", &w.live.with_extension("drafts").to_string_lossy()])
            .args(["--python", worker.python.as_deref().unwrap()])
            .output()
            .unwrap();
        let said: Value = serde_json::from_slice(&out.stdout).unwrap_or_else(|_| panic!("{}", String::from_utf8_lossy(&out.stderr)));
        assert_eq!(said["ok"], true, "{said}");
        said["onboard"].clone()
    };
    let customers = w.count("SELECT count(*) FROM objects.\"Customer\"");
    let good = tried("ort");
    assert_eq!((&good["read"], &good["records"]["Account"]["records"], &good["records"]["Account"]["links"]["customer"]), (&json!(true), &json!(customers), &json!(customers)), "{good}");
    let warned = good["warnings"].to_string();
    assert!(warned.contains("Account.nothing is empty on all 50") && warned.contains("Account.same comes out the same on all 50") && !warned.contains("Account.orders"), "{good}");
    assert_eq!(good["screens"][0]["name"], "accounts", "{good}");
    let names: Vec<String> = w.client().query("SELECT name FROM objects.\"Customer\"", &[]).unwrap().iter().map(|r| r.get(0)).collect();
    assert!(names.iter().all(|n| !good.to_string().contains(n.as_str())), "no value is in the answer: {good}");

    let bad = tried("orrt");
    assert_eq!((&bad["read"], &bad["formulas"]), (&json!(false), &Value::Null), "{bad}");
    assert!(bad["problems"].to_string().contains("orrt"), "{bad}");
    crate::store::drop_at(crate::mail::ERP_ADMIN, &erp_name);
    assert_eq!(w.count("SELECT count(*) FROM sepia.onboardings"), 0);
}
