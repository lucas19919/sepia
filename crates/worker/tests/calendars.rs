//! Calendars, quick edits and queues: Projects' Schedule is a `calendar` entry over `Task.due_on`, and
//! CRM's Leads change their stage, owner and callback in place with `quick_edit` and are worked as a call queue with
//! `queue_mode`. Every record each of them shows is read through `query` at the reader's clearance, and every change
//! runs the field's own action through the guard, so the screens add no read of their own.
//!
//! On crm, CRM's Client takes Customer over and its Opportunity is Deal; on maritime both packs go in as they are, so
//! nothing here knows either sample's business beyond the names a join gives. The guard: a task or a lead above
//! someone's clearance is on no day of their calendar, in no row of their table, in no queue and in no count, and they
//! can't change it. Needs the containers from `docker compose up` in `deploy/`.

use crate::apps::{CRM_CUSTOMERS, World, apps, done, made, run};
use sepia_engine::{Actor, Engine, actors};
use serde_json::{Value, json};

fn add(w: &World, e: &mut Engine<'_>, id: &str, level: &str, compartments: &[&str]) -> Actor {
    let live = w.live_model();
    let compartments: Vec<String> = compartments.iter().map(|c| c.to_string()).collect();
    let token = actors::add(&mut w.client(), &live.ontology, id, "person", level, &compartments, None).unwrap();
    e.authenticate(&token).unwrap()
}

fn install(w: &World, crm: Value, projects: Value) {
    w.change(json!({ "install_app": "crm", "joins": crm }));
    w.change(json!({ "install_app": "projects", "joins": projects }));
}

fn app<'v>(read: &'v Value, id: &str) -> Option<&'v Value> {
    read["apps"].as_array().unwrap().iter().find(|a| a["app"] == id)
}

fn entry<'v>(read: &'v Value, app_id: &str, name: &str) -> Option<&'v Value> {
    app(read, app_id)?["entries"].as_array().unwrap().iter().find(|e| e["name"] == name)
}

fn quick<'v>(entry: &'v Value, path: &str) -> Option<&'v Value> {
    entry["quick_edit"].as_array()?.iter().find(|f| f["path"] == path)
}

/// What a calendar reads for the days it shows: its type's records whose date falls in them, as Calendar.tsx asks.
fn days(e: &mut Engine<'_>, who: &Actor, entry: &Value, from: &str, to: &str) -> Value {
    let date = entry["date"]["path"].as_str().unwrap();
    let fields = json!([date, entry["late"], entry["open"]]);
    let read = e.call(who, "query", &json!({ "type": entry["type"], "filter": format!("{date} >= date(\"{from}\") && {date} < date(\"{to}\")"), "fields": fields, "sort": date, "limit": 500 }));
    assert!(read.get("error").is_none(), "{read}");
    read
}

/// What a table and its queue list: the type's records in the entry's order, as AppPlace.tsx asks.
fn queue(e: &mut Engine<'_>, who: &Actor, entry: &Value) -> Value {
    let read = e.call(who, "query", &json!({ "type": entry["type"], "fields": [], "sort": entry["sort"]["by"], "limit": 500 }));
    assert!(read.get("error").is_none(), "{read}");
    read
}

fn objects(read: &Value) -> Vec<String> {
    read["records"].as_array().unwrap().iter().map(|r| r["object"].as_str().unwrap().to_string()).collect()
}

/// One field of one record, as someone reads it.
fn field(e: &mut Engine<'_>, who: &Actor, object: &str, name: &str) -> Value {
    let ty = object.split_once('/').unwrap().0;
    let read = e.call(who, "query", &json!({ "type": ty, "filter": format!("this == record(\"{object}\")"), "fields": [name] }));
    read["records"][0]["fields"][name].clone()
}

/// Sam is in sales at internal, Fiona at confidential in every compartment, and Paul at public.
#[test]
fn on_crm_the_schedule_the_leads_quick_edits_and_the_call_queue_hold_only_what_a_reader_may_see() {
    let government = "INSERT INTO objects.\"Customer\" (_id, _source, _first_sync, _last_change, name, email, country, sales_id, industry, _level) VALUES
      ('crm:001G', 'crm', 1, 1, 'State Office', 'desk@state.example', 'US', '001G', 'Government', 2);";
    let w = World::new("samples/crm", &format!("{CRM_CUSTOMERS}{government}"));
    install(&w, json!({ "Client": { "take_over": "Customer" }, "Opportunity": { "as": "Deal" } }), json!({ "Invoice": { "as": "ProjectInvoice", "link": "Invoice" } }));
    let live = w.live_model();
    let mut e = Engine::open(&live, &w.store).unwrap();
    let (fiona, paul) = (w.person(&mut e, "fiona"), w.person(&mut e, "paul"));
    let sam = add(&w, &mut e, "sam", "internal", &["sales"]);

    // Two projects, one for the state's office and as secret as it, each with a task due in January 2020.
    let acme = made(&done(run(&mut e, &fiona, json!({ "type": "Project" }), "new", json!({ "name": "Portal", "customer": "Customer/crm:001A" }), "p-1")));
    let state = made(&done(run(&mut e, &fiona, json!({ "type": "Project" }), "new", json!({ "name": "Tender portal", "customer": "Customer/crm:001G" }), "p-2")));
    let kick_off = made(&done(run(&mut e, &fiona, json!({ "object": acme }), "add_task", json!({ "name": "Kick-off", "due_on": "2020-01-08" }), "t-1")));
    let review = made(&done(run(&mut e, &fiona, json!({ "object": state }), "add_task", json!({ "name": "Security review", "due_on": "2020-01-15" }), "t-2")));
    let done_task = made(&done(run(&mut e, &fiona, json!({ "object": acme }), "add_task", json!({ "name": "Wireframes", "due_on": "2020-01-03" }), "t-3")));
    done(run(&mut e, &fiona, json!({ "object": done_task }), "set_state", json!({ "state": "done" }), "t-3-done"));

    // Projects' Schedule: a calendar over the tasks' due dates, late and open marked, an empty day making a task.
    let read = apps(&mut e, &sam);
    let schedule = entry(&read, "projects", "schedule").unwrap_or_else(|| panic!("{read}")).clone();
    assert_eq!((schedule["view"].as_str(), schedule["type"].as_str()), (Some("calendar"), Some("Task")), "{schedule}");
    assert_eq!((schedule["date"]["path"].as_str(), schedule["date"]["kind"].as_str()), (Some("due_on"), Some("date")));
    assert_eq!((schedule["late"].as_str(), schedule["open"].as_str(), schedule["hours"].as_bool()), (Some("is_overdue"), Some("is_open"), Some(false)));
    assert_eq!(schedule["new_action"], json!({ "name": "new", "param": "due_on" }));
    // January as Sam reads it: Acme's tasks, the done one not open, and the state's task on no day.
    let his = days(&mut e, &sam, &schedule, "2019-12-30", "2020-02-10");
    assert_eq!(objects(&his), [done_task.clone(), kick_off.clone()], "{his}");
    assert_eq!(his["total"], 2);
    assert!(!his.to_string().contains("Security review") && !his.to_string().contains(&review), "{his}");
    let fields = |read: &Value, object: &str| read["records"].as_array().unwrap().iter().find(|r| r["object"] == object).unwrap()["fields"].clone();
    assert_eq!((fields(&his, &kick_off)["is_overdue"].as_bool(), fields(&his, &kick_off)["is_open"].as_bool()), (Some(true), Some(true)));
    assert_eq!(fields(&his, &done_task)["is_open"].as_bool(), Some(false));
    let hers = days(&mut e, &fiona, &schedule, "2019-12-30", "2020-02-10");
    assert_eq!(objects(&hers), [done_task.clone(), kick_off.clone(), review.clone()], "{hers}");
    // Making a task on an empty day gives it that day, and it's on the calendar.
    let made_on = made(&done(run(&mut e, &sam, json!({ "type": "Task" }), "new", json!({ "name": "Handover", "project": acme, "due_on": "2020-01-21" }), "t-4")));
    assert!(objects(&days(&mut e, &sam, &schedule, "2020-01-20", "2020-01-27")).contains(&made_on));

    // CRM's Leads: stage, owner and callback change in place, each by its own action, and a deal's stage, which needs
    // an approval above a limit, opens its form.
    let lead = |e: &mut Engine<'_>, name: &str, key: &str| made(&done(run(e, &fiona, json!({ "type": "Lead" }), "new", json!({ "name": name, "phone": "+49 30 1234", "owner": "Ida" }), key)));
    let (vogt, seiler, secret) = (lead(&mut e, "Praxis Vogt", "l-1"), lead(&mut e, "Weingut Seiler", "l-2"), lead(&mut e, "Kanzlei Hartmann", "l-3"));
    w.client().execute(&format!("UPDATE objects.\"Lead\" SET _level = 2 WHERE _id = '{}'", &secret["Lead/".len()..]), &[]).unwrap();
    let read = apps(&mut e, &sam);
    let leads = entry(&read, "crm", "leads").unwrap().clone();
    let stage = quick(&leads, "stage").unwrap_or_else(|| panic!("{leads}"));
    assert_eq!((stage["action"].as_str(), stage["param"].as_str(), stage["form"].as_bool()), (Some("set_stage"), Some("stage"), Some(false)), "{stage}");
    assert_eq!(stage["values"], json!(["new", "contacted", "qualified", "lost"]), "the action's values: converting is its own move");
    assert_eq!((quick(&leads, "owner").unwrap()["action"].as_str(), quick(&leads, "owner").unwrap()["form"].as_bool()), (Some("edit"), Some(false)));
    let callback = quick(&leads, "callback_on").unwrap();
    assert_eq!((callback["action"].as_str(), callback["kind"].as_str(), callback["required"].as_bool()), (Some("set_callback"), Some("date"), Some(false)));
    let deal_stage = quick(entry(&read, "crm", "opportunities").unwrap(), "stage").unwrap().clone();
    assert_eq!((deal_stage["action"].as_str(), deal_stage["form"].as_bool()), (Some("set_stage"), Some(true)), "{deal_stage}");
    let queue_mode = &leads["queue_mode"];
    assert_eq!((queue_mode["label"].as_str(), queue_mode["call"].as_str()), (Some("Start calling"), Some("phone")), "{queue_mode}");
    assert_eq!(queue_mode["log"]["name"], "log_call");
    assert_eq!(queue_mode["log"]["param"], "outcome");
    assert_eq!(queue_mode["log"]["values"], json!(["reached", "no_answer", "call_back", "not_interested"]));
    assert_eq!(queue_mode["log"]["form"], false);

    // Sam's table, queue and count hold the two leads he may read, and not the one above him.
    let his = queue(&mut e, &sam, &leads);
    assert_eq!(his["total"], 2, "{his}");
    let listed = objects(&his);
    assert!(listed.contains(&vogt) && listed.contains(&seiler) && !listed.contains(&secret), "{his}");
    assert_eq!(queue(&mut e, &fiona, &leads)["total"], 3);
    for tool in ["open", "read"] {
        let refused = e.call(&sam, tool, &json!({ "object": secret }));
        assert_eq!(refused["error"], "not_found", "{refused}");
        assert!(!refused.to_string().contains("Hartmann"), "{refused}");
    }
    // He can't change it in place either, and what's refused doesn't say what it is.
    let refused = run(&mut e, &sam, json!({ "object": secret }), "set_stage", json!({ "stage": "qualified" }), "q-0");
    assert_eq!(refused["error"], "not_found", "{refused}");
    assert!(!refused.to_string().contains("Hartmann"), "{refused}");

    // Changed in place, as a pill does: by the field's action, with only the value.
    done(run(&mut e, &sam, json!({ "object": vogt }), "set_stage", json!({ "stage": "qualified" }), "q-1"));
    done(run(&mut e, &sam, json!({ "object": vogt }), "edit", json!({ "owner": "Sam" }), "q-2"));
    done(run(&mut e, &sam, json!({ "object": vogt }), "set_callback", json!({ "callback_on": "2020-02-03" }), "q-3"));
    assert_eq!(field(&mut e, &sam, &vogt, "stage"), "qualified");
    assert_eq!(field(&mut e, &sam, &vogt, "owner"), "Sam");
    assert_eq!(field(&mut e, &sam, &vogt, "callback_on"), "2020-02-03");
    assert_eq!(field(&mut e, &sam, &vogt, "is_callback_due"), true);
    done(run(&mut e, &sam, json!({ "object": vogt }), "set_callback", json!({}), "q-4"));
    assert_eq!(field(&mut e, &sam, &vogt, "callback_on"), Value::Null, "an empty callback clears it");

    // Logging calls from the queue: reaching a new lead marks it contacted, a call back is tomorrow, and each call is an
    // interaction on the lead's history, so its last contact is today.
    done(run(&mut e, &sam, json!({ "object": seiler }), "log_call", json!({ "outcome": "reached" }), "c-1"));
    assert_eq!(field(&mut e, &sam, &seiler, "stage"), "contacted");
    done(run(&mut e, &sam, json!({ "object": seiler }), "log_call", json!({ "outcome": "call_back", "note": "Back from holiday on Monday." }), "c-2"));
    let tomorrow = e.call(&sam, "query", &json!({ "type": "Lead", "filter": format!("this == record(\"{seiler}\") && callback_on == add_days(today(), 1) && last_touched_on == today()") }));
    assert_eq!(tomorrow["total"], 1, "{tomorrow}");
    let calls = e.call(&sam, "query", &json!({ "type": "Interaction", "filter": format!("lead == record(\"{seiler}\") && kind == \"call\""), "fields": ["summary"] }));
    assert_eq!(calls["total"], 2, "{calls}");
    assert!(calls.to_string().contains("Back from holiday on Monday.") && calls.to_string().contains("Reached them."), "{calls}");

    // Paul, at public, can read no task or lead: neither tab is there for him, and no app's place shows either.
    let his = e.call(&paul, "apps", &json!({}));
    assert!(entry(&his, "projects", "schedule").is_none() && entry(&his, "crm", "leads").is_none(), "{his}");
    assert!(!his.to_string().contains("log_call") && !his.to_string().contains("is_overdue"), "{his}");
}

/// On maritime, CRM and Projects go in as they are: the same calendar, quick edits and queue, over types that know
/// nothing of shipping. Clara is at internal, Paul at public.
#[test]
fn on_maritime_the_same_views_work_over_the_packs_as_they_are() {
    let w = World::new("samples/maritime/model", "");
    install(&w, json!({}), json!({}));
    let live = w.live_model();
    let mut e = Engine::open(&live, &w.store).unwrap();
    let (fiona, clara, paul) = (w.person(&mut e, "fiona"), w.person(&mut e, "clara"), w.person(&mut e, "paul"));
    let client = made(&done(run(&mut e, &fiona, json!({ "type": "Client" }), "new", json!({ "name": "Kestrel Shipping" }), "c-1")));
    let project = made(&done(run(&mut e, &fiona, json!({ "type": "Project" }), "new", json!({ "name": "Fleet portal", "client": client }), "p-1")));
    let task = made(&done(run(&mut e, &fiona, json!({ "object": project }), "add_task", json!({ "name": "Port list import", "due_on": "2031-05-06" }), "t-1")));
    let secret = made(&done(run(&mut e, &fiona, json!({ "object": project }), "add_task", json!({ "name": "Sanctions screening hook", "due_on": "2031-05-07" }), "t-2")));
    w.client().execute(&format!("UPDATE objects.\"Task\" SET _level = 2 WHERE _id = '{}'", &secret["Task/".len()..]), &[]).unwrap();

    let read = apps(&mut e, &clara);
    let schedule = entry(&read, "projects", "schedule").unwrap_or_else(|| panic!("{read}")).clone();
    let hers = days(&mut e, &clara, &schedule, "2031-05-05", "2031-05-12");
    assert_eq!(objects(&hers), [task.clone()], "{hers}");
    assert_eq!(fields_of(&hers, &task)["is_overdue"], false, "a task due later isn't late");
    assert_eq!(objects(&days(&mut e, &fiona, &schedule, "2031-05-05", "2031-05-12")), [task.clone(), secret.clone()]);

    let leads = entry(&read, "crm", "leads").unwrap().clone();
    assert_eq!(leads["quick_edit"].as_array().unwrap().iter().map(|f| f["path"].as_str().unwrap()).collect::<Vec<_>>(), ["stage", "owner", "callback_on"]);
    assert_eq!(leads["queue_mode"]["log"]["name"], "log_call");
    let lead = made(&done(run(&mut e, &clara, json!({ "type": "Lead" }), "new", json!({ "name": "Baltic Feeder Lines" }), "l-1")));
    done(run(&mut e, &clara, json!({ "object": lead }), "set_stage", json!({ "stage": "contacted" }), "l-2"));
    assert_eq!(queue(&mut e, &clara, &leads)["total"], 1);

    let his = e.call(&paul, "apps", &json!({}));
    assert!(entry(&his, "projects", "schedule").is_none() && entry(&his, "crm", "leads").is_none(), "{his}");
}

fn fields_of(read: &Value, object: &str) -> Value {
    read["records"].as_array().unwrap().iter().find(|r| r["object"] == object).unwrap()["fields"].clone()
}
