//! Inline child grids: a record's parts as a grid, on two samples. On maritime, billing's invoice has
//! its lines as a grid: Fiona, cleared for prices, adds, changes and removes them, each by the pack's own action with its
//! own line on the audit log, and a save of many stops at the first that's refused. Clara, at internal, reads the lines
//! without their price, and with nothing she may change; Paul reads no invoice at all. Once the invoice is finalized,
//! its grid is locked and every change to it is refused. On crm, Projects' project has its tasks as a grid, and a task
//! taken off is dropped, so it isn't a row any more, while a project above someone's clearance has no grid for them.
//! There Sam is in sales at internal, so he reads the projects of clients at his level and none above it.
//!
//! Needs the containers from `docker compose up` in `deploy/`, and Python with the connectors' packages, which render
//! a finalized invoice's PDF.

use crate::apps::{CRM_CUSTOMERS, World, done, made, run};
use crate::mail::repo;
use sepia_engine::{Actor, Engine, actors};
use serde_json::{Value, json};

/// Someone in sales at internal, who reads crm's clients up to that level.
fn in_sales(w: &World, e: &mut Engine<'_>, id: &str) -> Actor {
    let live = w.live_model();
    let token = actors::add(&mut w.client(), &live.ontology, id, "person", "internal", &["sales".to_string()], None).unwrap();
    e.authenticate(&token).unwrap()
}

fn money(amount: f64) -> Value {
    json!({ "amount": amount, "currency": "EUR" })
}

fn grid<'v>(read: &'v Value, link: &str) -> &'v Value {
    read["grids"].as_array().unwrap_or_else(|| panic!("{read}")).iter().find(|g| g["link"] == link).unwrap_or_else(|| panic!("no grid of {link} in {read}"))
}

fn columns(grid: &Value) -> Vec<String> {
    grid["columns"].as_array().unwrap().iter().map(|c| c["path"].as_str().unwrap().to_string()).collect()
}

fn rows(grid: &Value) -> Vec<String> {
    grid["rows"].as_array().unwrap().iter().map(|r| r["object"].as_str().unwrap().to_string()).collect()
}

fn save(e: &mut Engine<'_>, who: &Actor, object: &str, link: &str, changes: Value, key: &str) -> Value {
    e.call(who, "save_parts", &json!({ "object": object, "link": link, "changes": changes, "key": key }))
}

/// A line as the grid adds it.
fn line(name: &str, quantity: f64, price: f64) -> Value {
    json!({ "do": "add", "values": { "name": name, "quantity": quantity, "unit": "hour", "unit_price": money(price) } })
}

fn runs_of(w: &World, who: &str) -> i64 {
    w.count(&format!("SELECT count(*) FROM sepia.audit WHERE actor_id = '{who}' AND tool = 'run_action'"))
}

#[test]
fn on_maritime_an_invoices_lines_follow_each_readers_clearance_save_in_order_and_lock_once_finalized() {
    std::env::set_current_dir(repo()).unwrap();
    let w = World::new("samples/maritime/model", "");
    w.change(json!({ "install_app": "crm", "joins": {} }));
    w.change(json!({ "install_app": "billing", "joins": {} }));
    let live = w.live_model();
    let mut e = Engine::open(&live, &w.store).unwrap();
    e.worker = Some(w.worker());
    let rosa = w.person(&mut e, "rosa");
    let firm = json!({ "legal_name": "Studio Beispiel", "street": "Musterweg 5", "postcode": "10115", "city": "Berlin", "country": "DE", "tax_number": "12/345/67890", "vat_id": "DE123456789", "iban": "DE89 3704 0044 0532 0130 00", "bic": "COBADEFFXXX", "default_tax_rate": 19, "payment_days": 14 });
    let set = sepia_engine::settings::change(&mut e, &rosa, &json!({ "do": "set_firm", "firm": firm }));
    assert!(set.get("error").is_none(), "{set}");
    let (fiona, clara, paul) = (w.person(&mut e, "fiona"), w.person(&mut e, "clara"), w.person(&mut e, "paul"));
    let client = made(&done(run(&mut e, &fiona, json!({ "type": "Client" }), "new", json!({ "name": "Kunde GmbH", "email": "ap@kunde.example", "street": "Hauptstraße 1", "postcode": "80331", "city": "München" }), "client")));
    let invoice = made(&done(run(&mut e, &fiona, json!({ "type": "Invoice" }), "new", json!({ "name": "Website", "client": client }), "invoice")));

    // A grid about to be made has the same columns and actions, and no rows.
    let fresh = e.call(&fiona, "parts", &json!({ "type": "Invoice" }));
    assert_eq!(grid(&fresh, "lines")["rows"], json!([]), "{fresh}");
    assert_eq!(grid(&fresh, "lines")["add"]["action"], "add_line", "{fresh}");

    // Fiona: every column, every action, and the total.
    let seen = e.call(&fiona, "parts", &json!({ "object": invoice }));
    let lines = grid(&seen, "lines");
    assert_eq!(columns(lines), ["name", "quantity", "unit", "unit_price", "tax_rate"], "{lines}");
    assert_eq!((lines["add"]["action"].as_str(), lines["edit"]["action"].as_str(), lines["remove"]["action"].as_str()), (Some("add_line"), Some("edit"), Some("remove_line")), "{lines}");
    assert_eq!(lines["remove"]["on"], "parent", "remove_line deletes the line from its invoice");
    assert_eq!(lines["total"]["of"], json!(["quantity", "unit_price"]), "{lines}");
    assert_eq!(lines["frozen"], false);

    // Three lines in one save: each is add_line, run as Fiona, with its own line on the audit log.
    let before = runs_of(&w, "fiona");
    let saved = save(&mut e, &fiona, &invoice, "lines", json!([line("Konzeption", 12.5, 95.0), line("Umsetzung", 20.0, 95.0), line("Hosting", 12.0, 29.0)]), "three");
    assert!(saved["refused"].is_null(), "{saved}");
    assert_eq!(saved["done"].as_array().unwrap().len(), 3, "{saved}");
    assert_eq!(runs_of(&w, "fiona") - before, 3, "each row is its own run_action call");
    assert_eq!(w.count("SELECT count(*) FROM sepia.audit WHERE actor_id = 'fiona' AND tool = 'save_parts' AND outcome = 'ok'"), 1);
    let read = e.call(&fiona, "parts", &json!({ "object": invoice }));
    let made_rows = rows(grid(&read, "lines"));
    assert_eq!(made_rows.len(), 3, "{read}");
    assert_eq!(grid(&read, "lines")["rows"][0]["values"]["name"], "Konzeption", "rows come in their position");

    // A save stops at the first that's refused: the second needs a name, so the third isn't made.
    let stopped = save(&mut e, &fiona, &invoice, "lines", json!([line("Support", 1.0, 49.0), { "do": "add", "values": { "quantity": 1, "unit_price": money(10.0) } }, line("Never", 1.0, 1.0)]), "stops");
    assert_eq!(stopped["done"].as_array().unwrap().len(), 1, "{stopped}");
    assert_eq!(stopped["refused"]["at"], 1, "{stopped}");
    assert_eq!(rows(grid(&e.call(&fiona, "parts", &json!({ "object": invoice })), "lines")).len(), 4, "what ran before it stays done, and nothing after it ran");

    // A row changes through the line's own edit, and comes off through remove_line, which deletes it (language 0.2):
    // it's gone from every read, and its history keeps it.
    let edited = save(&mut e, &fiona, &invoice, "lines", json!([{ "do": "edit", "row": made_rows[2], "values": { "quantity": 6 } }]), "edit");
    assert!(edited["refused"].is_null(), "{edited}");
    let removed = save(&mut e, &fiona, &invoice, "lines", json!([{ "do": "remove", "row": made_rows[2] }]), "remove");
    assert!(removed["refused"].is_null(), "{removed}");
    let after = e.call(&fiona, "parts", &json!({ "object": invoice }));
    assert!(!rows(grid(&after, "lines")).contains(&made_rows[2]), "{after}");
    let gone = e.call(&fiona, "open", &json!({ "object": made_rows[2] }));
    assert_eq!(gone["error"], "not_found", "a removed line is deleted: {gone}");
    let line_id = made_rows[2].trim_start_matches("LineItem/").to_string();
    assert_eq!(w.count(&format!("SELECT count(*) FROM sepia.history WHERE object_type = 'LineItem' AND object_id = '{line_id}' AND property = '_deleted'")), 1, "its history keeps it");
    // A change can only be one the grid offers, on one of its own rows.
    let elsewhere = save(&mut e, &fiona, &invoice, "lines", json!([{ "do": "edit", "row": made_rows[2], "values": { "quantity": 1 } }]), "gone");
    assert_eq!(elsewhere["refused"]["error"], "not_a_row", "{elsewhere}");
    let hidden_column = save(&mut e, &fiona, &invoice, "lines", json!([{ "do": "edit", "row": made_rows[0], "values": { "position": 9 } }]), "position");
    assert_eq!(hidden_column["refused"]["error"], "not_a_column", "{hidden_column}");

    // Clara reads the lines without their price, offered nothing, and the total that multiplies the price is withheld.
    let theirs = e.call(&clara, "parts", &json!({ "object": invoice }));
    let lines = grid(&theirs, "lines");
    assert_eq!(columns(lines), ["name", "quantity", "unit", "tax_rate"], "{lines}");
    assert!(lines["add"].is_null() && lines["edit"].is_null() && lines["remove"].is_null(), "{lines}");
    assert_eq!(lines["total"]["withheld"], true, "{lines}");
    assert!(!theirs.to_string().contains("unit_price") && !theirs.to_string().contains("1187.5"), "no price reaches her: {theirs}");
    assert_eq!(rows(lines).len(), 3, "she reads the same lines");
    let refused = save(&mut e, &clara, &invoice, "lines", json!([{ "do": "edit", "row": made_rows[0], "values": { "name": "Mine" } }]), "clara-edit");
    assert_eq!(refused["refused"]["error"], "not_allowed", "{refused}");
    let refused = save(&mut e, &clara, &invoice, "lines", json!([line("Mine", 1.0, 1.0)]), "clara-add");
    assert_eq!(refused["refused"]["error"], "not_allowed", "{refused}");
    // Paul reads no invoice: no grid, as for a record that isn't there.
    let nothing = e.call(&paul, "parts", &json!({ "object": invoice }));
    let missing = e.call(&paul, "parts", &json!({ "object": "Invoice/nothing" }));
    assert_eq!((nothing["error"].as_str(), nothing["message"].as_str()), (missing["error"].as_str(), missing["message"].as_str()), "{nothing}");
    let refused = save(&mut e, &paul, &invoice, "lines", json!([line("Mine", 1.0, 1.0)]), "paul");
    assert_eq!(refused["error"], missing["error"], "{refused}");

    // Finalized, the grid is locked: nothing offered, and every change refused, as its record is frozen.
    done(run(&mut e, &fiona, json!({ "object": invoice }), "finalize", json!({}), "final"));
    let locked = e.call(&fiona, "parts", &json!({ "object": invoice }));
    let lines = grid(&locked, "lines");
    assert!(lines["frozen"]["at"].is_string() && lines["frozen"]["number"].as_str().is_some_and(|n| n.starts_with("RE-")), "{lines}");
    assert!(lines["add"].is_null() && lines["edit"].is_null() && lines["remove"].is_null(), "{lines}");
    assert!(lines["columns"].as_array().unwrap().iter().all(|c| c["add"] == false && c["edit"] == false), "{lines}");
    assert_eq!(rows(lines).len(), 3, "its lines are still read");
    for (change, key) in [(json!({ "do": "edit", "row": made_rows[0], "values": { "quantity": 2 } }), "frozen-edit"), (json!({ "do": "remove", "row": made_rows[0] }), "frozen-remove"), (line("Late", 1.0, 1.0), "frozen-add")] {
        let refused = save(&mut e, &fiona, &invoice, "lines", json!([change]), key);
        assert_eq!(refused["refused"]["error"], "frozen", "{refused}");
    }
    // The line's own action is refused too, however it's asked for.
    let direct = run(&mut e, &fiona, json!({ "object": made_rows[0] }), "edit", json!({ "quantity": 2 }), "direct");
    assert_eq!(direct["error"], "frozen", "{direct}");
    // Clara sees it locked too, still without the price, and without the number unless she may read it.
    let theirs = e.call(&clara, "parts", &json!({ "object": invoice }));
    assert!(grid(&theirs, "lines")["frozen"]["at"].is_string(), "{theirs}");
}

#[test]
fn on_crm_a_projects_tasks_are_a_grid_a_dropped_task_leaves_it_and_a_project_above_someone_has_none_for_them() {
    let government = "INSERT INTO objects.\"Customer\" (_id, _source, _first_sync, _last_change, name, email, country, sales_id, industry, _level) VALUES
      ('crm:001G', 'crm', 1, 1, 'State Office', 'desk@state.example', 'US', '001G', 'Government', 2);";
    let w = World::new("samples/crm", &format!("{CRM_CUSTOMERS}{government}"));
    w.change(json!({ "install_app": "crm", "joins": { "Client": { "take_over": "Customer" }, "Opportunity": { "as": "Deal" } } }));
    w.change(json!({ "install_app": "projects", "joins": { "Invoice": { "as": "ProjectInvoice", "link": "Invoice" } } }));
    let live = w.live_model();
    let mut e = Engine::open(&live, &w.store).unwrap();
    let fiona = w.person(&mut e, "fiona");
    let sam = in_sales(&w, &mut e, "sam");
    let acme = made(&done(run(&mut e, &fiona, json!({ "type": "Project" }), "new", json!({ "name": "Portal", "customer": "Customer/crm:001A" }), "acme")));
    let state = made(&done(run(&mut e, &fiona, json!({ "type": "Project" }), "new", json!({ "name": "Tender portal", "customer": "Customer/crm:001G" }), "state")));

    // Sam works the tasks of a project he may read.
    let seen = e.call(&sam, "parts", &json!({ "object": acme }));
    let tasks = grid(&seen, "tasks");
    assert_eq!(columns(tasks), ["name", "assignee", "due_on", "estimate_hours", "state"], "{tasks}");
    assert_eq!((tasks["add"]["action"].as_str(), tasks["edit"]["action"].as_str(), tasks["remove"]["action"].as_str()), (Some("add_task"), Some("edit"), Some("set_state")), "{tasks}");
    assert_eq!(tasks["remove"]["on"], "row", "a task is dropped by its own set_state");
    let state_column = tasks["columns"].as_array().unwrap().iter().find(|c| c["path"] == "state").unwrap();
    assert_eq!((state_column["add"].as_bool(), state_column["edit"].as_bool()), (Some(false), Some(false)), "the state isn't typed in: {tasks}");
    let added = save(
        &mut e,
        &sam,
        &acme,
        "tasks",
        json!([
            { "do": "add", "values": { "name": "Kick-off", "due_on": "2030-01-05", "estimate_hours": 4 } },
            { "do": "add", "values": { "name": "Design", "due_on": "2030-01-20", "estimate_hours": 30 } },
        ]),
        "tasks",
    );
    assert!(added["refused"].is_null(), "{added}");
    let read = e.call(&sam, "parts", &json!({ "object": acme }));
    let made_rows = rows(grid(&read, "tasks"));
    assert_eq!(made_rows.len(), 2, "{read}");
    // A state given that the grid doesn't type in is refused, not set.
    let state_typed = save(&mut e, &sam, &acme, "tasks", json!([{ "do": "edit", "row": made_rows[0], "values": { "state": "done" } }]), "typed-state");
    assert_eq!(state_typed["refused"]["error"], "not_a_column", "{state_typed}");
    // Taken off, the task is dropped by its own action: still a task, no longer a row.
    let dropped = save(&mut e, &sam, &acme, "tasks", json!([{ "do": "remove", "row": made_rows[0] }]), "drop");
    assert!(dropped["refused"].is_null(), "{dropped}");
    let after = e.call(&sam, "parts", &json!({ "object": acme }));
    assert_eq!(rows(grid(&after, "tasks")), [made_rows[1].clone()], "{after}");
    let task = e.call(&sam, "open", &json!({ "object": made_rows[0] }));
    assert_eq!(task["properties"]["state"], "dropped", "{task}");

    // The state's project is above Sam: no grid, as for one that isn't there, and nothing saved on it.
    let none = e.call(&sam, "parts", &json!({ "object": state }));
    let missing = e.call(&sam, "parts", &json!({ "object": "Project/nothing" }));
    assert_eq!((none["error"].as_str(), none["message"].as_str()), (missing["error"].as_str(), missing["message"].as_str()), "{none}");
    let refused = save(&mut e, &sam, &state, "tasks", json!([{ "do": "add", "values": { "name": "Peek" } }]), "peek");
    assert_eq!(refused["error"], missing["error"], "{refused}");
    assert_eq!(w.count("SELECT count(*) FROM objects.\"Task\" WHERE name = 'Peek'"), 0);
    // Fiona may read it, and works its grid.
    let theirs = e.call(&fiona, "parts", &json!({ "object": state }));
    assert!(grid(&theirs, "tasks")["add"].is_object(), "{theirs}");
}
