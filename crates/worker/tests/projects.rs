//! Projects: the second pack, in `samples/apps/projects`, installed after CRM as a change. A project is
//! for one of CRM's clients and is started from an opportunity that was won; its tasks, deliverables and invoices are
//! tracked as Sepia's own records, its overdue and scope signals reach Decisions, and its weekly update agent writes a
//! client's update with every number cited, for a person to approve.
//!
//! Where the firm bills already, Projects' Invoice is installed under another name and linked to the firm's own: on
//! unseen to the ERP's Invoice, on crm to the billing system's. On crm CRM's Client took Customer over and its
//! Opportunity is Deal, so a project's links are `customer` and `deal` there: nothing here knows any of the samples'
//! businesses beyond those names.
//!
//! The guard: a project for a client above someone's clearance is never listed, counted or opened by them, nor its
//! tasks or invoices, and an invoice's amount is read and counted only by someone cleared for it. Needs the containers
//! from `docker compose up` in `deploy/`.

use crate::apps::{CRM_CUSTOMERS, World, apps, done, made, run};
use crate::fake_model::FakeModel;
use crate::mail::http;
use sepia_engine::{Actor, Engine, actors, agents, manager};
use sepia_ontology::Compiled;
use sepia_ontology::check::Checker;
use serde_json::{Value, json};

/// How Projects' Invoice joins a model that bills already: under another name, linked to the firm's own.
fn linked_invoices() -> Value {
    json!({ "Invoice": { "as": "ProjectInvoice", "link": "Invoice" } })
}

/// CRM, then Projects, installed as changes. Says what the Projects change was, as Changes reads it.
fn with_projects(w: &World, crm_joins: Value, joins: Value) -> Value {
    w.change(json!({ "install_app": "crm", "joins": crm_joins }));
    let (read, published) = w.change(json!({ "install_app": "projects", "joins": joins }));
    assert_eq!(read["title"], "Install Projects", "{read}");
    assert!(published["applied"]["owned_types"].to_string().contains("Project"), "{published}");
    read
}

fn add(w: &World, e: &mut Engine<'_>, id: &str, kind: &str, level: &str, compartments: &[&str]) -> Actor {
    let live = w.live_model();
    let compartments: Vec<String> = compartments.iter().map(|c| c.to_string()).collect();
    let token = actors::add(&mut w.client(), &live.ontology, id, kind, level, &compartments, None).unwrap();
    e.authenticate(&token).unwrap()
}

fn app<'v>(read: &'v Value, id: &str) -> &'v Value {
    read["apps"].as_array().unwrap().iter().find(|a| a["app"] == id).unwrap_or_else(|| panic!("no {id} in {read}"))
}

fn entry<'v>(app: &'v Value, name: &str) -> &'v Value {
    app["entries"].as_array().unwrap().iter().find(|e| e["name"] == name).unwrap_or_else(|| panic!("no {name} in {app}"))
}

fn paths(entry: &Value, key: &str) -> Vec<String> {
    entry[key].as_array().unwrap().iter().map(|c| c["path"].as_str().or(c["name"].as_str()).unwrap().to_string()).collect()
}

/// The open flags of one rule on one record.
fn flags(w: &World, object: &str, rule: &str) -> i64 {
    let (ty, id) = object.split_once('/').unwrap();
    w.count(&format!("SELECT count(*) FROM sepia.flags WHERE object_type = '{ty}' AND object_id = '{id}' AND rule = '{rule}' AND closed_at IS NULL"))
}

/// Checks every rule's flags, as the worker does after an action: an action checks only the records it changed, so a
/// project's signal that reads its deliverables moves on the worker's next round.
fn refresh(w: &World, compiled: &Compiled) {
    let checker = Checker::new(&compiled.ontology, compiled.bindings.as_ref(), &compiled.profiles);
    checker.run();
    sepia_actions::flags::refresh(&mut w.client(), compiled, &checker, None).unwrap();
}

/// What the agent's tools answered, from what the fake model heard last, to say why a step went wrong.
fn replies(heard: &str) -> String {
    let heard: Value = serde_json::from_str(heard).unwrap_or(Value::Null);
    let last = heard["chat"].as_array().and_then(|c| c.last()).cloned().unwrap_or(Value::Null);
    last["messages"].as_array().into_iter().flatten().filter(|m| m["role"] == "tool").map(|m| m["content"].to_string()).collect::<Vec<_>>().join("\n")
}

fn money(amount: i64) -> Value {
    json!({ "amount": amount, "currency": "EUR" })
}

/// A field of one record, as the query reads it for someone.
fn field(e: &mut Engine<'_>, who: &Actor, object: &str, name: &str) -> Value {
    let ty = object.split_once('/').unwrap().0;
    let read = e.call(who, "query", &json!({ "type": ty, "filter": format!("this == record(\"{object}\")"), "fields": [name] }));
    read["records"][0]["fields"][name].clone()
}

#[test]
fn on_unseen_a_won_opportunity_becomes_a_project_its_work_is_tracked_and_invoiced_and_its_signals_reach_decisions() {
    let w = World::new("samples/unseen/model", "");
    let read = with_projects(&w, json!({ "Client": { "link": "Customer" } }), linked_invoices());
    // The change is reviewed part by part: every type it adds, and the link to unseen's own invoices.
    let parts = read["parts"].to_string();
    for part in ["Project", "Task", "Deliverable", "ProjectInvoice", "Project.from_opportunity", "Project.write_update", "ProjectInvoice.link_invoice"] {
        assert!(parts.contains(&format!("\"{part}\"")), "{part} isn't a part: {parts}");
    }
    assert!(read.to_string().contains("links ProjectInvoice to the model's Invoice"), "{read}");
    let live = w.live_model();
    assert_eq!(live.ontology.object_types["Project"].links["client"].to, "Client");
    assert_eq!(live.ontology.object_types["Project"].links["opportunity"].to, "Opportunity");
    assert_eq!(live.ontology.object_types["ProjectInvoice"].links["invoice"].to, "Invoice");

    let mut e = Engine::open(&live, &w.store).unwrap();
    let (rosa, fiona) = (w.person(&mut e, "rosa"), w.person(&mut e, "fiona"));

    // Its place: its overview, then a tab for each of its types, beside CRM's.
    let read = apps(&mut e, &fiona);
    let projects = app(&read, "projects");
    assert_eq!((projects["name"].as_str(), projects["icon"].as_str()), (Some("Projects"), Some("briefcase")), "{projects}");
    let tabs: Vec<(&str, &str)> = projects["entries"].as_array().unwrap().iter().map(|e| (e["name"].as_str().unwrap(), e["view"].as_str().unwrap())).collect();
    assert_eq!(tabs, [("overview", "overview"), ("projects", "table"), ("tasks", "board"), ("schedule", "calendar"), ("deliverables", "table"), ("invoices", "table")]);
    assert_eq!(entry(projects, "invoices")["type"], "ProjectInvoice");
    assert_eq!(paths(entry(projects, "projects"), "columns")[1], "client");
    assert_eq!(entry(projects, "projects")["columns"][1]["to"], "Client");
    assert_eq!(projects["suggested_agents"][0]["id"], "weekly_update", "its suggested agent is offered");
    // CRM can't be uninstalled while Projects needs it.
    let refused = manager::start_onboarding(&mut e, &rosa, &w.worker(), &json!({ "uninstall_app": "crm" }));
    assert!(refused.to_string().contains("Projects needs CRM, so uninstall Projects first, then CRM."), "{refused}");

    // A won opportunity becomes a project, with the opportunity's client, amount and owner.
    let client = made(&done(run(&mut e, &fiona, json!({ "type": "Client" }), "new", json!({ "name": "Kessler Bau" }), "client-1")));
    let opportunity = made(&done(run(
        &mut e,
        &fiona,
        json!({ "type": "Opportunity" }),
        "new",
        json!({ "name": "New website", "client": client, "amount": money(24000), "stage": "negotiation", "owner": "Lena" }),
        "opp-1",
    )));
    let early = run(&mut e, &fiona, json!({ "type": "Project" }), "from_opportunity", json!({ "opportunity": opportunity }), "project-0");
    assert_ne!(early["state"], "done", "an opportunity that isn't won doesn't become a project: {early}");
    done(run(&mut e, &fiona, json!({ "object": opportunity }), "set_stage", json!({ "stage": "won" }), "won-1"));
    let handled = |e: &mut Engine<'_>, who: &Actor| e.call(who, "decisions", &json!({ "limit": 0 }))["kinds"]["handle"].as_i64().unwrap();
    let before = handled(&mut e, &fiona);
    let started = json!({ "opportunity": opportunity, "hours_budget": 100, "due_on": "2020-06-30", "starts_on": "2020-03-01" });
    let project = made(&done(run(&mut e, &fiona, json!({ "type": "Project" }), "from_opportunity", started.clone(), "project-1")));
    let opened = e.call(&fiona, "open", &json!({ "object": project }));
    assert_eq!((opened["properties"]["name"].as_str(), opened["properties"]["state"].as_str(), opened["properties"]["owner"].as_str()), (Some("New website"), Some("active"), Some("Lena")), "{opened}");
    assert_eq!(opened["properties"]["budget"]["amount"].as_f64(), Some(24000.0), "{opened}");
    assert_eq!(e.call(&fiona, "query", &json!({ "type": "Client", "filter": "count(projects) > 0" }))["total"], 1);
    assert_eq!(e.call(&fiona, "query", &json!({ "type": "Opportunity", "filter": "project != null" }))["total"], 1);
    let again = run(&mut e, &fiona, json!({ "type": "Project" }), "from_opportunity", started, "project-2");
    assert_ne!(again["state"], "done", "an opportunity becomes one project, once: {again}");

    // Its tasks and deliverables are tracked: 115 hours planned on 100 sold is scope creep, and a late task is overdue.
    let design = made(&done(run(&mut e, &fiona, json!({ "object": project }), "add_task", json!({ "name": "Design", "estimate_hours": 60, "due_on": "2020-04-01" }), "task-1")));
    assert_eq!(flags(&w, &design, "overdue"), 1, "the late task raised no signal");
    done(run(&mut e, &fiona, json!({ "object": project }), "add_task", json!({ "name": "Build", "estimate_hours": 55, "assignee": "Jonas" }), "task-2"));
    done(run(&mut e, &fiona, json!({ "object": design }), "log_hours", json!({ "hours": 12.5 }), "hours-1"));
    done(run(&mut e, &fiona, json!({ "object": design }), "set_state", json!({ "state": "done" }), "task-3"));
    assert_eq!(flags(&w, &design, "overdue"), 0, "a task done closes its signal");
    let site = made(&done(run(&mut e, &fiona, json!({ "object": project }), "add_deliverable", json!({ "name": "Live site" }), "deliverable-1")));
    done(run(&mut e, &fiona, json!({ "object": site }), "set_state", json!({ "state": "delivered" }), "deliverable-2"));
    assert_eq!(field(&mut e, &fiona, &project, "open_task_count"), 1);
    assert_eq!(field(&mut e, &fiona, &project, "logged_hours").as_f64(), Some(12.5));
    assert_eq!(flags(&w, &project, "scope_creep"), 1, "115 hours planned on 100 sold raised no signal");
    assert_eq!(flags(&w, &project, "overdue"), 1, "the late project raised no signal");
    // Both reach Decisions, as signals for a person to handle, beside the update it's due: each is a piece of work on
    // the project. Unseen has hundreds of its own, so they're counted rather than found on the queue's first page.
    let work = e.call(&fiona, "work", &json!({ "object": project, "owner": "all" }));
    let said = work.to_string();
    assert!(said.contains("scope_creep") && said.contains("overdue") && said.contains("update_due"), "{work}");
    assert_eq!(handled(&mut e, &fiona), before + 3, "the project's three signals aren't in Decisions");
    // A deliverable the client asked for later is scope creep too, until it's dropped or the work is resold.
    done(run(&mut e, &fiona, json!({ "object": project }), "edit", json!({ "hours_budget": 120 }), "edit-1"));
    assert_eq!(flags(&w, &project, "scope_creep"), 0, "selling more hours closes the signal");
    let extra = made(&done(run(&mut e, &fiona, json!({ "object": project }), "add_deliverable", json!({ "name": "Newsletter", "in_scope": false }), "deliverable-3")));
    assert_eq!(flags(&w, &project, "scope_creep"), 1, "a deliverable added later raised no signal");
    done(run(&mut e, &fiona, json!({ "object": extra }), "set_state", json!({ "state": "dropped" }), "deliverable-4"));
    refresh(&w, &live);
    assert_eq!(flags(&w, &project, "scope_creep"), 0, "dropping the extra deliverable closes the signal on the worker's next round");

    // An invoice is drafted, by default for what's left of the budget, issued, and linked to the firm's own.
    let first = made(&done(run(&mut e, &fiona, json!({ "object": project }), "draft_invoice", json!({ "name": "First half", "amount": money(12000) }), "invoice-1")));
    let rest = made(&done(run(&mut e, &fiona, json!({ "object": project }), "draft_invoice", json!({ "name": "Second half" }), "invoice-2")));
    assert!(first.starts_with("ProjectInvoice/"), "{first}");
    assert_eq!(e.call(&fiona, "open", &json!({ "object": rest }))["properties"]["amount"]["amount"].as_f64(), Some(12000.0), "the second bills what's left");
    assert_eq!(e.call(&fiona, "open", &json!({ "object": first }))["properties"]["state"], "draft");
    done(run(&mut e, &fiona, json!({ "object": first }), "issue", json!({ "number": "P-2020-001" }), "issue-1"));
    let issued = e.call(&fiona, "open", &json!({ "object": first }));
    assert_eq!((issued["properties"]["state"].as_str(), issued["properties"]["number"].as_str()), (Some("issued"), Some("P-2020-001")), "{issued}");
    assert_eq!(field(&mut e, &fiona, &project, "invoiced")["amount"].as_f64(), Some(24000.0));
    let theirs: String = w.client().query_one("SELECT _id FROM objects.\"Invoice\" WHERE _level <= 2 ORDER BY _id LIMIT 1", &[]).unwrap().get(0);
    done(run(&mut e, &fiona, json!({ "object": first }), "link_invoice", json!({ "invoice": format!("Invoice/{theirs}") }), "link-1"));
    let linked = e.call(&fiona, "query", &json!({ "type": "Invoice", "filter": "project_invoice != null", "fields": ["invoice_number", "project_invoice.name"] }));
    assert_eq!(linked["total"], 1, "{linked}");
    assert!(linked.to_string().contains("First half"), "the firm's invoice shows what it billed: {linked}");

    // The weekly update agent: the project hasn't had an update since it started, so it's due one. The agent writes
    // it with every number cited, and a person approves it before it's kept. A number it typed itself is refused.
    assert_eq!(flags(&w, &project, "update_due"), 1, "{project} isn't due an update");
    let weekly = add(&w, &mut e, "weekly", "agent", "internal", &[]);
    let _ = weekly;
    agents::set(&mut w.client(), "weekly", "Write each client's weekly update.", &["Project.update_due".to_string()], None).unwrap();
    let model = FakeModel::start();
    // The read gives the project's values in the model's order: its budget fifth and the hours it pays for sixth.
    let cited = json!([
        { "id": 1, "call": "c1", "path": "/values/values/4/value" },
        { "id": 2, "call": "c1", "path": "/values/values/5/value" },
    ]);
    let script = json!([
        { "calls": [{ "name": "read", "args": { "object": project } }] },
        { "calls": [{ "name": "Project_write_update", "args": { "object": project, "params": { "text": "2 tasks are still open." }, "reason": "The client is due an update." } }] },
        { "calls": [{ "name": "Project_write_update", "args": { "object": project, "params": { "text": "The budget is [[1]], for [[2]] hours of work." }, "reason": "The client is due an update.", "facts": cited } }] },
        { "calls": [{ "name": "give_answer", "args": { "text": "I wrote the update, for a person to approve.", "facts": [] } }] },
    ]);
    http(model.port as u64, "POST", "/_script", &script.to_string());
    let url = model.url();
    let endpoint = sepia_gateway::NewEndpoint { name: "main", url: &url, model: "fake-model", runs: "inside", highest_level: "internal", compartments: &live.ontology.compartments, key_env: None, dimensions: None, closest_distance: None };
    sepia_gateway::add(&mut w.client(), &live.ontology.levels, &endpoint).unwrap();
    sepia_gateway::assign(&mut w.client(), "agent:weekly", "main").unwrap();
    let round = agents::run_once(&mut e);
    let heard = http(model.port as u64, "GET", "/_requests", "");
    assert!(heard.contains("not_grounded"), "a number the agent typed itself was let through: {round}");
    let run_row = w.client().query_one("SELECT state, params, evidence FROM sepia.runs WHERE action = 'write_update' AND actor_id = 'weekly'", &[]).unwrap_or_else(|e| panic!("the agent proposed no update ({e}): {round}\n{}", replies(&heard)));
    let (state, params, evidence): (String, Value, Value) = (run_row.get(0), run_row.get(1), run_row.get(2));
    assert_eq!(state, "waiting", "a person approves a client's update first");
    let text = params["text"].as_str().unwrap_or_default();
    assert!(text.starts_with("The budget is ") && text.contains("24") && text.ends_with(" 120 hours of work."), "the numbers are Sepia's, put in where they're cited: {params}");
    assert_eq!(evidence["facts"].as_array().map(Vec::len), Some(2), "every number is cited: {evidence}");
    assert!(e.call(&fiona, "open", &json!({ "object": project }))["properties"]["last_update"].is_null(), "nothing is kept before it's approved");
}

/// The guard on crm, where CRM's Client takes the firm's Customer over and a government customer is confidential. Sam
/// is in sales at internal, Clara at internal outside sales, Fiona at confidential in every compartment.
#[test]
fn on_crm_a_project_for_a_client_above_someones_clearance_and_an_invoices_amount_are_never_shown_or_counted_to_them() {
    let government = "INSERT INTO objects.\"Customer\" (_id, _source, _first_sync, _last_change, name, email, country, sales_id, industry, _level) VALUES
      ('crm:001G', 'crm', 1, 1, 'State Office', 'desk@state.example', 'US', '001G', 'Government', 2);";
    let w = World::new("samples/crm", &format!("{CRM_CUSTOMERS}{government}"));
    with_projects(&w, json!({ "Client": { "take_over": "Customer" }, "Opportunity": { "as": "Deal" } }), linked_invoices());
    let live = w.live_model();
    let project_type = &live.ontology.object_types["Project"];
    assert_eq!((project_type.links["customer"].to.as_str(), project_type.links["deal"].to.as_str()), ("Customer", "Deal"), "a project's links follow CRM's types");
    assert_eq!(live.ontology.object_types["ProjectInvoice"].links["invoice"].to, "Invoice", "linked to crm's own invoices");

    let mut e = Engine::open(&live, &w.store).unwrap();
    let (fiona, clara) = (w.person(&mut e, "fiona"), w.person(&mut e, "clara"));
    let sam = add(&w, &mut e, "sam", "person", "internal", &["sales"]);

    // A won deal becomes a project here too, under crm's names.
    let deal = made(&done(run(&mut e, &fiona, json!({ "type": "Deal" }), "new", json!({ "name": "Portal", "customer": "Customer/crm:001A", "amount": money(9000), "stage": "negotiation" }), "deal-1")));
    done(run(&mut e, &fiona, json!({ "object": deal }), "set_stage", json!({ "stage": "won" }), "won-1"));
    let acme = made(&done(run(&mut e, &fiona, json!({ "type": "Project" }), "from_opportunity", json!({ "deal": deal }), "project-1")));
    let state = made(&done(run(
        &mut e,
        &fiona,
        json!({ "type": "Project" }),
        "new",
        json!({ "name": "Tender portal", "customer": "Customer/crm:001G", "budget": money(80000), "due_on": "2020-01-31" }),
        "project-2",
    )));
    // The state's project is as secret as its customer, and so are its task and invoice.
    assert_eq!(w.count(&format!("SELECT _level::bigint FROM objects.\"Project\" WHERE _id = '{}'", &state["Project/".len()..])), 2);
    let state_task = made(&done(run(&mut e, &fiona, json!({ "object": state }), "add_task", json!({ "name": "Security review", "due_on": "2020-01-15" }), "task-1")));
    done(run(&mut e, &fiona, json!({ "object": acme }), "add_task", json!({ "name": "Kick-off" }), "task-2"));
    let state_invoice = made(&done(run(&mut e, &fiona, json!({ "object": state }), "draft_invoice", json!({ "name": "Deposit", "amount": money(40000) }), "invoice-1")));
    let acme_invoice = made(&done(run(&mut e, &fiona, json!({ "object": acme }), "draft_invoice", json!({ "name": "All of it" }), "invoice-2")));
    assert_eq!(w.count(&format!("SELECT _level::bigint FROM objects.\"ProjectInvoice\" WHERE _id = '{}'", &state_invoice["ProjectInvoice/".len()..])), 2);

    // Fiona reads both projects and both amounts.
    assert_eq!(e.call(&fiona, "query", &json!({ "type": "Project" }))["total"], 2);
    assert_eq!(field(&mut e, &fiona, &acme_invoice, "amount")["amount"].as_f64(), Some(9000.0));

    // Sam reads Acme's project, and the state's isn't there for him: not listed, counted, opened, or on its customer.
    let listed = e.call(&sam, "query", &json!({ "type": "Project", "fields": ["name", "customer", "budget"] }));
    assert_eq!(listed["total"], 1, "{listed}");
    assert!(!listed.to_string().contains("Tender") && !listed.to_string().contains("80000"), "{listed}");
    assert_eq!(e.call(&sam, "query", &json!({ "type": "Customer", "filter": "count(projects) > 0" }))["total"], 1);
    assert_eq!(e.call(&sam, "query", &json!({ "type": "Task" }))["total"], 1);
    for object in [&state, &state_task, &state_invoice] {
        for tool in ["open", "read"] {
            let refused = e.call(&sam, tool, &json!({ "object": object }));
            assert_eq!(refused["error"], "not_found", "{tool} {object}: {refused}");
            assert!(!refused.to_string().contains("Tender") && !refused.to_string().contains("Security review"), "{refused}");
        }
    }
    let signals = e.call(&sam, "flags", &json!({}));
    assert!(!signals.to_string().contains(&state) && !signals.to_string().contains(&state_task), "{signals}");
    let decisions = e.call(&sam, "decisions", &json!({}));
    assert!(!decisions.to_string().contains(&state) && !decisions.to_string().contains("Tender"), "{decisions}");

    // An invoice's amount is confidential: Sam sees Acme's invoice without it, can't narrow or count by it, and
    // what's been invoiced on a project is withheld from him.
    let invoices = e.call(&sam, "query", &json!({ "type": "ProjectInvoice", "fields": ["name", "amount"] }));
    assert_eq!(invoices["total"], 1, "{invoices}");
    assert_eq!(invoices["records"][0]["fields"]["amount"], json!({ "withheld": true }), "{invoices}");
    assert!(!invoices.to_string().contains("9000") && !invoices.to_string().contains("40000"), "{invoices}");
    let narrowed = e.call(&sam, "query", &json!({ "type": "ProjectInvoice", "filter": "amount != null" }));
    assert!(narrowed.get("error").is_some(), "Sam narrowed invoices by an amount he can't read: {narrowed}");
    assert_eq!(field(&mut e, &sam, &acme, "invoiced"), json!({ "withheld": true }));
    // In the app's place, the amount and what was invoiced aren't columns for him, and he can't draft an invoice or
    // change one's amount.
    let read = apps(&mut e, &sam);
    let projects = app(&read, "projects");
    assert!(!paths(entry(projects, "invoices"), "columns").contains(&"amount".to_string()), "{projects}");
    assert!(!paths(entry(projects, "projects"), "columns").contains(&"invoiced".to_string()), "{projects}");
    assert!(!paths(entry(projects, "projects"), "actions").contains(&"draft_invoice".to_string()), "{projects}");
    assert_eq!(paths(entry(projects, "invoices"), "actions"), ["issue", "mark_paid", "cancel"], "{projects}");
    let fionas = apps(&mut e, &fiona);
    assert!(paths(entry(app(&fionas, "projects"), "invoices"), "columns").contains(&"amount".to_string()));

    // Projects' Overview: Sam has no widget over invoices' amounts, and the numbers left in its row widen to fill it.
    // No number, bar or row of his counts the state's project or its task.
    let mut overview = |who: &Actor| {
        let read = e.call(who, "overview", &json!({ "app": "projects", "entry": "overview" }));
        assert!(read.get("error").is_none(), "{read}");
        read
    };
    let label = |read: &Value, label: &str| read["widgets"].as_array().unwrap().iter().find(|w| w["label"] == label).cloned();
    let his = overview(&sam);
    assert!(label(&his, "Open invoices").is_none(), "{his}");
    assert!(!his.to_string().contains("40000") && !his.to_string().contains("Tender") && !his.to_string().contains(&state), "{his}");
    let active = label(&his, "Active projects").unwrap();
    assert_eq!((active["width"].as_i64(), active["result"]["total"]["now"]["count"].as_i64()), (Some(4), Some(1)), "{active}");
    assert_eq!(label(&his, "Overdue tasks").unwrap()["result"]["total"]["now"]["count"], 0, "the state's overdue task isn't his to count");
    let hours = label(&his, "Hours logged against budget").unwrap();
    assert!(hours["compared"]["groups"].is_array(), "logged hours are compared with the budget: {hours}");
    assert!(!hours.to_string().contains("Tender"), "{hours}");
    let hers = overview(&fiona);
    let invoices = label(&hers, "Open invoices").unwrap_or_else(|| panic!("{hers}"));
    assert_eq!(invoices["result"]["measure"], "ProjectInvoice.total_amount", "the widget follows Invoice to the name it was installed under");
    assert_eq!(label(&hers, "Active projects").unwrap()["result"]["total"]["now"]["count"], 2);
    assert_eq!(label(&hers, "Overdue tasks").unwrap()["result"]["total"]["now"]["count"], 1);
    // Clara can read no project, task or invoice, so Projects has no overview for her.
    assert_eq!(e.call(&clara, "overview", &json!({ "app": "projects", "entry": "overview" }))["error"], "not_found");

    // Cross-filtering it: a project narrows the tasks and signals through their link to it, and not the chart it
    // was picked on. For Sam, the state's project, by its name, reads as one that isn't there, and a filter on its
    // customer, on an invoice's confidential amount, or on what isn't there is refused, alike.
    let mut filtered = |who: &Actor, filters: Value| e.call(who, "overview", &json!({ "app": "projects", "entry": "overview", "filters": filters }));
    let named = |name: &str| json!([{ "type": "Project", "path": "name", "value": name }]);
    let count = |read: &Value, label: &str| read["widgets"].as_array().unwrap().iter().find(|w| w["label"] == label).map(|w| (w["filtered"] == true, w["result"]["total"]["now"]["count"].as_i64()));
    let tender = filtered(&fiona, named("Tender portal"));
    assert_eq!(count(&tender, "Overdue tasks"), Some((true, Some(1))), "{tender}");
    assert_eq!(count(&tender, "Active projects"), Some((true, Some(1))), "{tender}");
    assert_eq!(count(&tender, "Hours logged against budget").map(|c| c.0), Some(false), "the chart it was picked on keeps every bar");
    assert_eq!(tender["widgets"].as_array().unwrap().iter().filter(|w| w["filtered"] == true).count(), 6, "{tender}");
    let theirs = filtered(&fiona, json!([{ "type": "Project", "path": "customer", "value": "Customer/crm:001G" }]));
    assert_eq!(count(&theirs, "Overdue tasks"), Some((true, Some(1))), "{theirs}");
    let behind = filtered(&sam, named("Tender portal"));
    let nothing = filtered(&sam, named("No such project"));
    assert_eq!(count(&behind, "Overdue tasks"), Some((true, Some(0))), "{behind}");
    assert_eq!(behind.to_string().replace("Tender portal", "N"), nothing.to_string().replace("No such project", "N"), "{behind}");
    let refusals: Vec<Value> = [
        json!([{ "type": "Project", "path": "customer", "value": "Customer/crm:001G" }]),
        json!([{ "type": "Project", "path": "customer", "value": "Customer/crm:none" }]),
        json!([{ "type": "ProjectInvoice", "path": "amount", "value": 40000 }]),
        json!([{ "type": "ProjectInvoice", "path": "nothing_here", "value": 40000 }]),
        json!([{ "type": "Nothing", "path": "name", "value": "Tender portal" }]),
    ]
    .into_iter()
    .map(|filters| filtered(&sam, filters))
    .collect();
    assert_eq!(refusals[0]["error"], "bad_filter", "{}", refusals[0]);
    for refused in &refusals {
        assert_eq!(refused, &refusals[0], "every refused filter answers alike");
        assert!(!refused.to_string().contains("State") && !refused.to_string().contains("amount"), "{refused}");
    }

    // Clara isn't in sales, so no project is anything to her.
    let hers = e.call(&clara, "query", &json!({ "type": "Project" }));
    assert!(hers.get("error").is_some() || hers["total"] == 0, "{hers}");
    assert_eq!(e.call(&clara, "open", &json!({ "object": acme }))["error"], "not_found");
}
