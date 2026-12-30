//! Moving in: a firm's records imported from a CSV or an XLSX into types Sepia owns, on two samples,
//! maritime and crm, with CRM installed. An import is the type's own create action, run once per row as the person
//! importing, so it writes only what the action writes, each row on the audit log with the file and the row; the import
//! itself is logged without the file. A dry run says what each row would become and makes nothing. A column fills a
//! parameter by name, or as the person maps it; rows are matched on the type's title against the records already
//! there, and against the rows above them; a cell naming a record is looked up by its title.
//!
//! The guard, at two clearances: finding what's there and looking a record up are reads as the person importing, so a
//! record above them is never matched, found, named or counted, and they never learn it exists. A type they can't read
//! isn't offered, and importing into it is refused like any other request for it. A model working for a person may
//! check a file but not import it.
//!
//! The files are in tests/fixtures/import: the clients as an XLSX that openpyxl wrote, and their contacts as a CSV split
//! by semicolons in Windows-1252, as German Excel saves one. Needs the containers from `docker compose up` in `deploy/`.

use crate::apps::{CRM_CUSTOMERS, World, done, made, run};
use crate::fake_model::FakeModel;
use crate::mail::http;
use crate::mail::repo;
use sepia_engine::{Actor, Engine, actors, manager};
use serde_json::{Value, json};

fn base64(bytes: &[u8]) -> String {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

fn fixture(name: &str) -> String {
    base64(&std::fs::read(repo().join("tests/fixtures/import").join(name)).unwrap())
}

/// The clients file's columns, which are German, mapped to CRM's parameters.
fn client_columns() -> Value {
    json!({ "name": "Firma", "email": "E-Mail", "street": "Straße", "postcode": "PLZ", "city": "Ort", "country": "Land", "vat_id": "USt-IdNr." })
}

fn import(e: &mut Engine<'_>, who: &Actor, args: Value) -> Value {
    e.call(who, "import", &args)
}

fn ok(answer: Value) -> Value {
    assert!(answer.get("error").is_none(), "{answer}");
    answer
}

/// Someone at internal in every compartment the model has, so only a record's level keeps it from them.
fn internal(w: &World, e: &mut Engine<'_>, id: &str) -> Actor {
    let live = w.live_model();
    let token = actors::add(&mut w.client(), &live.ontology, id, "person", "internal", &live.ontology.compartments, None).unwrap();
    e.authenticate(&token).unwrap()
}

fn count(w: &World, ty: &str) -> i64 {
    w.count(&format!("SELECT count(*) FROM objects.\"{ty}\""))
}

/// The parameter of an importable action that names a record of `of`.
fn record_param(listed: &Value, ty: &str, of: &str) -> String {
    let t = listed["types"].as_array().unwrap().iter().find(|t| t["type"] == ty).unwrap_or_else(|| panic!("{ty} isn't importable: {listed}"));
    t["params"].as_array().unwrap().iter().find(|p| p["of"] == of).and_then(|p| p["name"].as_str()).unwrap_or_else(|| panic!("{t}")).to_string()
}

#[test]
fn on_maritime_clients_and_their_contacts_move_in_from_an_xlsx_and_a_csv_and_a_hidden_client_stays_hidden() {
    let w = World::new("samples/maritime/model", "");
    w.change(json!({ "install_app": "crm", "joins": {} }));
    let live = w.live_model();
    let mut e = Engine::open(&live, &w.store).unwrap();
    let (rosa, fiona, clara, paul) = (w.person(&mut e, "rosa"), w.person(&mut e, "fiona"), w.person(&mut e, "clara"), w.person(&mut e, "paul"));

    // What the firm keeps already: Acme, and the state's office, which is confidential.
    made(&done(run(&mut e, &fiona, json!({ "type": "Client" }), "new", json!({ "name": "Acme", "email": "ap@acme.example" }), "acme")));
    let state = made(&done(run(&mut e, &rosa, json!({ "type": "Client" }), "new", json!({ "name": "State Office" }), "state")));
    w.client().execute("UPDATE objects.\"Client\" SET _level = 2 WHERE name = 'State Office'", &[]).unwrap();

    // Without a file, it says what each person may import into: CRM's types for Clara, nothing for Paul.
    let listed = ok(import(&mut e, &clara, json!({})));
    let types: Vec<&str> = listed["types"].as_array().unwrap().iter().map(|t| t["type"].as_str().unwrap()).collect();
    assert!(types.contains(&"Client") && types.contains(&"Contact") && types.contains(&"Lead"), "{listed}");
    assert!(!types.contains(&"Vessel"), "a type a source fills isn't offered: {listed}");
    assert_eq!(ok(import(&mut e, &paul, json!({})))["types"], json!([]));

    // Sepia matches each German column to the parameter that means the same, and Firma names the client.
    let file = fixture("clients.xlsx");
    let guessed = ok(import(&mut e, &fiona, json!({ "type": "Client", "name": "clients.xlsx", "content_base64": file })));
    assert_eq!(guessed["ready"], true, "{guessed}");
    assert_eq!(guessed["mapping"], client_columns());
    assert_eq!(guessed["unmapped"], json!([]));
    assert_eq!(guessed["file"]["sheets"], json!(["Kunden", "Notizen"]));
    assert_eq!(guessed["columns"][0], "Firma");

    // Mapped, the dry run says what each row would become, and makes nothing. For Fiona, State Office is already there.
    let args = json!({ "type": "Client", "name": "clients.xlsx", "content_base64": file, "columns": client_columns() });
    let checked = ok(import(&mut e, &fiona, args.clone()));
    assert_eq!(checked["ready"], true);
    assert_eq!(checked["match_on"], json!(["name"]), "rows are matched on the title by default");
    assert_eq!(checked["counts"], json!({ "new": 2, "duplicate": 2, "repeated": 1, "problem": 1 }), "{checked}");
    let rows = checked["rows"].as_array().unwrap();
    assert_eq!(rows[0]["params"], json!({ "name": "Kessler Bau GmbH", "email": "info@kessler-bau.example", "street": "Hauptstraße 1", "postcode": "80331", "city": "München", "country": "DE", "vat_id": "DE111111111" }));
    assert_eq!(rows[2], json!({ "row": 4, "state": "repeated", "repeats_row": 2 }));
    assert_eq!(rows[3]["state"], "duplicate");
    assert_eq!(rows[4]["row"], 6);
    assert!(rows[4]["problem"].as_str().unwrap().contains("`name` is required"), "{checked}");
    assert_eq!(rows[5]["duplicate_of"], state.as_str());
    assert_eq!(count(&w, "Client"), 2, "a dry run made something");

    // Clara, at internal, can't read State Office: to her it's a new row, and nothing she's told names or counts it.
    let hers = ok(import(&mut e, &clara, args.clone()));
    assert_eq!(hers["counts"], json!({ "new": 3, "duplicate": 1, "repeated": 1, "problem": 1 }), "{hers}");
    assert!(!hers.to_string().contains(&state), "{hers}");

    // A model working for Fiona may check the file, but not import it.
    let mut copilot = fiona.clone();
    copilot.via = Some("copilot".to_string());
    assert_eq!(import(&mut e, &copilot, args.clone())["counts"]["new"], 2);
    let mut asked = args.clone();
    asked["dry_run"] = json!(false);
    asked["key"] = json!("clients-1");
    assert_eq!(import(&mut e, &copilot, asked.clone())["error"], "reads_only");
    assert_eq!(count(&w, "Client"), 2);

    // Fiona imports it: the new rows are made by Client's own action, each on the audit log with its row.
    let imported = ok(import(&mut e, &fiona, asked.clone()));
    assert_eq!((imported["done"].as_u64(), imported["waiting"].as_u64(), imported["refused"].as_u64()), (Some(2), Some(0), Some(0)), "{imported}");
    assert_eq!(count(&w, "Client"), 4);
    let kessler = imported["made"][0]["object"].as_str().unwrap().to_string();
    let opened = e.call(&clara, "open", &json!({ "object": kessler }));
    assert_eq!((opened["properties"]["city"].as_str(), opened["properties"]["postcode"].as_str()), (Some("München"), Some("80331")), "{opened}");
    assert_eq!(w.count("SELECT count(*) FROM sepia.audit WHERE actor_id = 'fiona' AND tool = 'run_action' AND outcome = 'ok' AND args->>'reason' LIKE 'Imported from clients.xlsx, row %'"), 2);
    assert_eq!(w.count("SELECT count(*) FROM sepia.runs WHERE run_key LIKE 'import:clients-1:%'"), 2);
    // The import is on the record as one call, without the file.
    let logged: Value = w.client().query_one("SELECT args FROM sepia.audit WHERE actor_id = 'fiona' AND tool = 'import' AND args->>'dry_run' = 'false' AND outcome = 'ok'", &[]).unwrap().get(0);
    assert!(logged["content_base64"].as_str().unwrap().contains("not kept here"), "{logged}");
    assert!(!logged.to_string().contains(&file[..40]));

    // Again with the same key, nothing is made twice: every row is there now.
    let again = ok(import(&mut e, &fiona, asked));
    assert_eq!(again["done"], 0, "{again}");
    // Kessler's repeat further down is now a duplicate too, of the record the first import made.
    assert_eq!(again["counts"], json!({ "new": 0, "duplicate": 5, "repeated": 0, "problem": 1 }), "{again}");
    assert_eq!(count(&w, "Client"), 4);

    // The contacts, from a CSV in Windows-1252, each linked to the client its row names. Clara can't read State
    // Office, so Mia's row is a problem for her, and the answer doesn't say the client exists.
    let contacts = json!({ "type": "Contact", "name": "contacts.csv", "content_base64": fixture("contacts.csv"), "columns": { "name": "Name", "client": "Kunde", "role": "Rolle", "email": "E-Mail" } });
    let checked = ok(import(&mut e, &clara, contacts.clone()));
    assert_eq!(checked["file"]["delimiter"], ";");
    assert_eq!(checked["counts"], json!({ "new": 2, "duplicate": 0, "repeated": 0, "problem": 2 }), "{checked}");
    let problems = checked["problems"].to_string();
    assert!(problems.contains("no Client you can read called `State Office`") && problems.contains("Unbekannt GmbH"), "{problems}");
    assert!(!checked.to_string().contains(&state), "{checked}");
    assert_eq!(checked["rows"][0]["params"]["name"], "Jürgen Weiß", "the file's Windows-1252 is read");
    assert_eq!(checked["rows"][0]["params"]["client"], kessler.as_str());
    // Fiona finds State Office.
    assert_eq!(ok(import(&mut e, &fiona, contacts.clone()))["counts"]["new"], 3);
    let mut go = contacts;
    go["dry_run"] = json!(false);
    go["key"] = json!("contacts-1");
    let imported = ok(import(&mut e, &clara, go));
    assert_eq!(imported["done"], 2, "{imported}");
    let linked = e.call(&clara, "linked", &json!({ "object": kessler, "link": "contacts" }));
    assert!(linked.to_string().contains("Jürgen Weiß"), "{linked}");

    // Paul reads no client: importing into one is refused as for a type that isn't there, and on the record.
    let refused = import(&mut e, &paul, args);
    assert_eq!(refused["error"], "unknown_type", "{refused}");
    assert_eq!(w.count("SELECT count(*) FROM sepia.audit WHERE actor_id = 'paul' AND tool = 'import' AND outcome = 'refused'"), 1);
}

#[test]
fn on_crm_leads_move_in_from_an_xlsx_contacts_find_only_the_customers_a_reader_may_read_and_a_synced_type_is_refused() {
    let government = "INSERT INTO objects.\"Customer\" (_id, _source, _first_sync, _last_change, name, email, country, industry, sales_id, _level) VALUES
      ('crm:001G', 'crm', 1, 1, 'State Office', 'desk@state.example', 'US', 'Government', '001G', 2);";
    let w = World::new("samples/crm", &format!("{CRM_CUSTOMERS}{government}"));
    w.change(json!({ "install_app": "crm", "joins": { "Client": { "take_over": "Customer" }, "Opportunity": { "as": "Deal" } } }));
    let live = w.live_model();
    let mut e = Engine::open(&live, &w.store).unwrap();
    let fiona = w.person(&mut e, "fiona");
    let ines = internal(&w, &mut e, "ines");

    // CRM's client took over crm's Customer, so Sepia keeps it now and it's offered. crm's Invoice is still filled by
    // its source, so it isn't, and importing into it is refused with why.
    let listed = ok(import(&mut e, &fiona, json!({})));
    assert!(listed.to_string().contains("\"type\":\"Customer\""), "{listed}");
    assert!(!listed.to_string().contains("\"type\":\"Invoice\""), "{listed}");
    let clients = fixture("clients.xlsx");
    let refused = import(&mut e, &fiona, json!({ "type": "Invoice", "name": "clients.xlsx", "content_base64": clients, "columns": { "name": "Firma" } }));
    assert_eq!(refused["error"], "not_owned", "{refused}");
    assert!(refused["fix"].as_str().unwrap().contains("source"), "{refused}");

    // The same XLSX comes in as leads: every firm is new as a lead, the repeat and the nameless row aren't made.
    let leads = json!({ "type": "Lead", "name": "clients.xlsx", "content_base64": clients, "columns": { "name": "Firma", "email": "E-Mail" }, "dry_run": false, "key": "leads-1" });
    let imported = ok(import(&mut e, &fiona, leads));
    assert_eq!(imported["counts"], json!({ "new": 4, "duplicate": 0, "repeated": 1, "problem": 1 }), "{imported}");
    assert_eq!(imported["done"], 4);
    assert_eq!(count(&w, "Lead"), 4);
    let opened = e.call(&fiona, "open", &json!({ "object": imported["made"][0]["object"] }));
    assert_eq!(opened["properties"]["stage"], "new", "the action set what it always sets: {opened}");

    // Contacts at crm's customers, from a UTF-8 CSV with commas. The state's office is above Ines, so she can't name it.
    let param = record_param(&listed, "Contact", "Customer");
    let csv = "Name,Customer,Role\nAda Park,Acme,Buyer\nBo Lind,bolt,Owner\nCy Ward,State Office,Clerk\n";
    let contacts = json!({ "type": "Contact", "name": "people.csv", "content_base64": base64(csv.as_bytes()), "columns": { "name": "Name", param.as_str(): "Customer", "role": "Role" } });
    let hers = ok(import(&mut e, &ines, contacts.clone()));
    assert_eq!(hers["file"]["delimiter"], ",");
    assert_eq!(hers["counts"], json!({ "new": 2, "duplicate": 0, "repeated": 0, "problem": 1 }), "{hers}");
    assert_eq!(hers["rows"][1]["params"][&param], "Customer/crm:001B", "a name is found whatever its case");
    assert!(!hers.to_string().contains("crm:001G"), "{hers}");
    assert_eq!(ok(import(&mut e, &fiona, contacts.clone()))["counts"]["new"], 3);
    // Made, they're written together with their links, and the state's office stays at the level its industry gives it.
    let mut go = contacts;
    go["dry_run"] = json!(false);
    go["key"] = json!("people-1");
    let imported = ok(import(&mut e, &fiona, go));
    assert_eq!((imported["done"].as_i64(), count(&w, "Contact")), (Some(3), 3), "{imported}");
    let linked = "FROM sepia.links l JOIN sepia.history h ON h.object_type = 'Contact' AND h.object_id = l.from_id AND h.property = 'link:' || l.link AND h.new_value = to_jsonb(l.to_id) AND h.run_id IS NOT NULL
                  WHERE l.from_type = 'Contact' AND l.to_type = 'Customer'";
    assert_eq!((w.count(&format!("SELECT count(*) {linked}")), w.count(&format!("SELECT count(DISTINCT l.xmin::text) {linked}"))), (3, 1));
    assert_eq!(w.count("SELECT _level::bigint FROM objects.\"Customer\" WHERE _id = 'crm:001G'"), 2);
}

// One drop for spreadsheets: a file read without a type says which types it fits; a column a type lacks is
// added to it as a change; a file that fits nothing is drafted as a new type, whose level is the one chosen, written
// into the type before anyone approves it. Drafting and both changes are for people with Build. A model that words a
// draft sees each column's name and shape, and the cells only when it's cleared for all the person is.

/// A file as the app sends it.
fn dropped(name: &str, csv: &str) -> Value {
    json!({ "name": name, "content_base64": base64(csv.as_bytes()) })
}

/// Approves and publishes a change a drop started, as the person who started it.
fn publish(w: &World, e: &mut Engine<'_>, who: &Actor, started: &Value) {
    let name = started["name"].as_str().unwrap_or_else(|| panic!("{started}"));
    assert_eq!((started["state"].as_str(), started["kind"].as_str()), (Some("drafted"), Some("add")), "{started}");
    ok(manager::onboarding_step(e, who, &w.worker(), name, &json!({ "do": "approve" })));
    ok(manager::onboarding_step(e, who, &w.worker(), name, &json!({ "do": "publish" })));
}

fn types_of(listed: &Value) -> Vec<String> {
    listed["types"].as_array().unwrap().iter().map(|t| t["type"].as_str().unwrap().to_string()).collect()
}

const BUYERS: &str = "Name,Email,Works at,Budget,Source\nAnn Lee,ann@lee.example,Acme,1200,Web\nBo Kim,bo@kim.example,Bolt,800,Fair\nCy Dorn,cy@dorn.example,Acme,950,Web\nDi Ross,di@ross.example,Bolt,1500,Web\n";

#[test]
fn on_maritime_a_dropped_file_fits_a_type_gains_a_field_and_becomes_a_new_type_at_the_level_chosen() {
    let mut w = World::new("samples/maritime/model", "");
    w.change(json!({ "install_app": "crm", "joins": {} }));
    // Bert looks after the model too, but at internal.
    w.add_person("bert", "internal", &[]);
    w.client().execute("UPDATE sepia.actors SET role = 'model' WHERE id = 'bert'", &[]).unwrap();
    let live = w.live_model();
    let mut e = Engine::open(&live, &w.store).unwrap();
    let (fiona, clara) = (w.person(&mut e, "fiona"), w.person(&mut e, "clara"));
    let acme = made(&done(run(&mut e, &fiona, json!({ "type": "Client" }), "new", json!({ "name": "Acme" }), "acme")));
    made(&done(run(&mut e, &fiona, json!({ "type": "Client" }), "new", json!({ "name": "Bolt" }), "bolt")));

    // Read without a type, the clients file fits Client, and Rating is a whole number Client doesn't have.
    let clients = dropped("clients.csv", "Name,Email,Rating\nKessler Bau,info@kessler.example,4\nNord Reederei,ops@nord.example,5\n");
    let read = ok(import(&mut e, &clara, clients.clone()));
    assert_eq!((read["fits"][0]["type"].as_str(), read["fits"][0]["action"].as_str()), (Some("Client"), Some("new")), "{read}");
    assert_eq!(read["may_change"], false);
    let rating = read["profile"].as_array().unwrap().iter().find(|c| c["name"] == "Rating").unwrap();
    assert_eq!(rating["kind"], "integer", "{read}");
    // That's the plan: into Client, with what the import would make as Sepia matched it, and nothing made.
    assert_eq!(read["into"], "Client");
    assert_eq!(read["checked"]["counts"]["new"], 2, "{read}");
    assert_eq!(read["checked"]["mapping"], json!({ "name": "Name", "email": "Email" }));
    assert!(read["checked"].get("rows").is_none() && read.get("draft").is_none(), "{read}");
    // A file named for a type goes into it, though another type takes its columns as well.
    let leads = ok(import(&mut e, &clara, dropped("leads.csv", "Name,Email\nKai Berg,kai@berg.example\n")));
    assert_eq!(leads["into"], "Lead", "{leads}");
    // A file that fits nothing is planned as a new type for someone who may make one, and as nothing for Clara.
    let odd = dropped("kilns.csv", "Kiln,Fired\nNorth,2026-11-02\nSouth,2026-11-03\n");
    let theirs = ok(import(&mut e, &clara, odd.clone()));
    assert!(theirs["into"].is_null() && theirs.get("draft").is_none(), "{theirs}");
    assert_eq!(ok(import(&mut e, &fiona, odd))["draft"]["type"], "Kiln");
    assert_eq!(count(&w, "Client"), 2, "planning made something");

    // Clara has no Build, so she can't add it or draft a type. Fiona adds it as a change, and imports the file with it.
    let add = json!({ "add_fields": { "type": "Client", "action": "new", "fields": [{ "column": "Rating", "name": "rating", "label": "Rating", "kind": "integer" }] } });
    assert_eq!(manager::start_onboarding(&mut e, &clara, &w.worker(), &add)["error"], "not_a_model_manager");
    let mut drafting = clients.clone();
    drafting["draft"] = json!(true);
    assert_eq!(import(&mut e, &clara, drafting.clone())["error"], "not_a_model_manager");
    let started = manager::start_onboarding(&mut e, &fiona, &w.worker(), &add);
    assert_eq!(started["columns"], json!({ "rating": "Rating" }), "{started}");
    publish(&w, &mut e, &fiona, &started);
    let live = w.live_model();
    let mut e = Engine::open(&live, &w.store).unwrap();
    let (fiona, clara, paul, bert) = (w.person(&mut e, "fiona"), w.person(&mut e, "clara"), w.person(&mut e, "paul"), w.person(&mut e, "bert"));
    let mut go = clients.clone();
    go["type"] = json!("Client");
    go["columns"] = json!({ "name": "Name", "email": "Email", "rating": "Rating" });
    go["dry_run"] = json!(false);
    go["key"] = json!("clients-rated");
    let imported = ok(import(&mut e, &fiona, go));
    assert_eq!(imported["done"], 2, "{imported}");
    let opened = e.call(&clara, "open", &json!({ "object": imported["made"][0]["object"] }));
    assert_eq!(opened["properties"]["rating"], 4, "{opened}");

    // A file that fits nothing is drafted as a new type: its name from the file, a kind for each column, and the
    // Works at column suggested as a link to Client, whose records its values name.
    let buyers = dropped("buyers.csv", BUYERS);
    let mut drafting = buyers.clone();
    drafting["draft"] = json!(true);
    assert_eq!(import(&mut e, &paul, drafting.clone())["error"], "not_a_model_manager");
    let draft = ok(import(&mut e, &fiona, drafting.clone()))["draft"].clone();
    assert_eq!(draft["type"], "Buyer", "{draft}");
    assert_eq!(draft["worded_by"], "sepia", "no model is set to draft, so Sepia's own words stand");
    let kinds: Vec<(String, String)> = draft["fields"].as_array().unwrap().iter().map(|f| (f["column"].as_str().unwrap().to_string(), f["kind"].as_str().unwrap().to_string())).collect();
    assert_eq!(kinds, vec![("Name".into(), "string".into()), ("Email".into(), "email".into()), ("Works at".into(), "enum".into()), ("Budget".into(), "integer".into()), ("Source".into(), "enum".into())]);
    assert_eq!(draft["fields"][0]["title"], true);
    assert!(draft["suggestions"].as_array().unwrap().iter().any(|s| s["column"] == "Works at" && s["to"] == "Client"), "{draft}");
    assert_eq!(draft["levels"], json!(["public", "internal", "confidential"]), "no level above Fiona's own");

    // Fiona makes it confidential and links Works at to Client. Bert can't give it a level above his own.
    let mut given = draft.clone();
    given["level"] = json!("confidential");
    for f in given["fields"].as_array_mut().unwrap() {
        if f["column"] == "Works at" {
            f["kind"] = json!("link");
            f["to"] = json!("Client");
        }
    }
    let theirs = manager::start_onboarding(&mut e, &bert, &w.worker(), &json!({ "from_file": given }));
    assert_eq!(theirs["error"], "bad_level", "{theirs}");
    assert_eq!(manager::start_onboarding(&mut e, &clara, &w.worker(), &json!({ "from_file": given }))["error"], "not_a_model_manager");
    let started = manager::start_onboarding(&mut e, &fiona, &w.worker(), &json!({ "from_file": given }));
    assert_eq!(started["type"], "Buyer", "{started}");
    // Who can read it is in the change itself, before anyone approves it.
    let change = e.call(&fiona, "change", &json!({ "name": started["name"] }));
    assert!(change.to_string().contains("confidential"), "{change}");
    // The change is logged without the file.
    assert_eq!(w.count("SELECT count(*) FROM sepia.audit WHERE args::text LIKE '%ann@lee.example%'"), 0);
    publish(&w, &mut e, &fiona, &started);

    let live = w.live_model();
    let mut e = Engine::open(&live, &w.store).unwrap();
    let (fiona, clara, bert) = (w.person(&mut e, "fiona"), w.person(&mut e, "clara"), w.person(&mut e, "bert"));
    assert!(types_of(&ok(import(&mut e, &fiona, json!({})))).contains(&"Buyer".to_string()));
    let mut go = buyers.clone();
    go["type"] = json!("Buyer");
    go["columns"] = started["columns"].clone();
    go["dry_run"] = json!(false);
    go["key"] = json!("buyers-1");
    let imported = ok(import(&mut e, &fiona, go.clone()));
    assert_eq!(imported["done"], 4, "{imported}");
    let linked = e.call(&fiona, "linked", &json!({ "object": acme, "link": "buyers" }));
    assert!(linked.to_string().contains("Ann Lee") && linked.to_string().contains("Cy Dorn"), "{linked}");
    // The draft and the import are logged without the file.
    let logged: Value = w.client().query_one("SELECT args FROM sepia.audit WHERE actor_id = 'fiona' AND tool = 'import' AND args->>'draft' = 'true' AND outcome = 'ok'", &[]).unwrap().get(0);
    assert!(logged["content_base64"].as_str().unwrap().contains("not kept here"), "{logged}");

    // Clara and Bert, at internal, are below Buyer: it isn't offered, a file never fits it, importing into it is refused
    // as for a type that isn't there, and adding a field to it says nothing of its fields.
    for who in [&clara, &bert] {
        assert!(!types_of(&ok(import(&mut e, who, json!({})))).contains(&"Buyer".to_string()));
        let read = ok(import(&mut e, who, buyers.clone()));
        assert!(!read["fits"].to_string().contains("Buyer"), "{read}");
        let mut theirs = go.clone();
        theirs["key"] = json!(format!("buyers-{}", who.id));
        assert_eq!(import(&mut e, who, theirs)["error"], "unknown_type");
    }
    let drafted = ok(import(&mut e, &bert, drafting))["draft"].clone();
    assert!(!drafted["link_types"].to_string().contains("\"Buyer\""), "{drafted}");
    let add = json!({ "add_fields": { "type": "Buyer", "action": "new", "fields": [{ "column": "Notes", "name": "notes", "label": "Notes", "kind": "string" }] } });
    let refused = manager::start_onboarding(&mut e, &bert, &w.worker(), &add);
    assert_eq!(refused["error"], "unknown_type", "{refused}");
    assert!(!refused.to_string().contains("budget") && !refused.to_string().contains("works_at"), "{refused}");
    assert_eq!(count(&w, "Buyer"), 4);
}

#[test]
fn on_crm_a_model_wording_a_draft_sees_only_column_shapes_unless_cleared_and_the_new_type_links_to_customers() {
    let w = World::new("samples/crm", CRM_CUSTOMERS);
    let live = w.live_model();
    let mut e = Engine::open(&live, &w.store).unwrap();
    let (rosa, fiona) = (w.person(&mut e, "rosa"), w.person(&mut e, "fiona"));
    let orders = dropped("orders.csv", "Order,Customer,Amount,Placed\nORD-4471-SECRET,Acme,120.50,2026-11-02\nORD-4472-SECRET,Bolt,80.25,2026-11-03\nORD-4473-SECRET,Dune,42.10,2026-11-04\n");
    let mut drafting = orders.clone();
    drafting["draft"] = json!(true);

    // A model at public words the draft: it's told each column's name and kind, never a cell.
    let model = FakeModel::start();
    let worded = json!([{ "text": "{\"meaning\": \"An order a customer placed.\", \"fields\": {\"Amount\": {\"label\": \"Amount\", \"meaning\": \"What the order comes to.\"}}}" }]);
    http(model.port as u64, "POST", "/_script", &worded.to_string());
    let url = model.url();
    let low = sepia_gateway::NewEndpoint { name: "low", url: &url, model: "fake-model", runs: "inside", highest_level: "public", compartments: &[], key_env: None, dimensions: None, closest_distance: None };
    sepia_gateway::add(&mut w.client(), &live.ontology.levels, &low).unwrap();
    sepia_gateway::assign(&mut w.client(), "modelling", "low").unwrap();
    let draft = ok(import(&mut e, &fiona, drafting.clone()))["draft"].clone();
    assert_eq!((draft["type"].as_str(), draft["worded_by"].as_str(), draft["meaning"].as_str()), (Some("Order"), Some("model"), Some("An order a customer placed.")), "{draft}");
    let amount = draft["fields"].as_array().unwrap().iter().find(|f| f["column"] == "Amount").unwrap();
    assert_eq!((amount["kind"].as_str(), amount["meaning"].as_str()), (Some("decimal"), Some("What the order comes to.")), "{draft}");
    let heard = http(model.port as u64, "GET", "/_requests", "");
    assert!(heard.contains("Amount") && heard.contains("Placed"), "{heard}");
    for cell in ["ORD-4471", "Acme", "120.5", "2026-11-02"] {
        assert!(!heard.contains(cell), "a cell reached a model that isn't cleared for it: {cell} in {heard}");
    }
    // The model only words it: the kinds and the link Sepia found stand.
    assert!(draft["suggestions"].as_array().unwrap().iter().any(|s| s["column"] == "Customer" && s["to"] == "Customer"), "{draft}");

    // Cleared for everything Rosa is, a model sees a few of the cells too.
    http(model.port as u64, "POST", "/_script", &worded.to_string());
    let all = live.ontology.compartments.clone();
    let high = sepia_gateway::NewEndpoint { name: "high", url: &url, model: "fake-model", runs: "inside", highest_level: "restricted", compartments: &all, key_env: None, dimensions: None, closest_distance: None };
    sepia_gateway::add(&mut w.client(), &live.ontology.levels, &high).unwrap();
    sepia_gateway::assign(&mut w.client(), "modelling", "high").unwrap();
    ok(import(&mut e, &rosa, drafting.clone()));
    let heard = http(model.port as u64, "GET", "/_requests", "");
    assert!(heard.contains("ORD-4471-SECRET"), "{heard}");

    // Fiona creates it at internal, linking orders to the customers they name, and imports the file.
    let mut given = draft.clone();
    given["level"] = json!("internal");
    for f in given["fields"].as_array_mut().unwrap() {
        if f["column"] == "Customer" {
            f["kind"] = json!("link");
            f["to"] = json!("Customer");
        }
    }
    let started = manager::start_onboarding(&mut e, &fiona, &w.worker(), &json!({ "from_file": given }));
    publish(&w, &mut e, &fiona, &started);
    let live = w.live_model();
    let mut e = Engine::open(&live, &w.store).unwrap();
    let fiona = w.person(&mut e, "fiona");
    let ines = internal(&w, &mut e, "ines");
    let mut go = orders.clone();
    go["type"] = json!("Order");
    go["columns"] = started["columns"].clone();
    go["dry_run"] = json!(false);
    go["key"] = json!("orders-1");
    let imported = ok(import(&mut e, &fiona, go));
    assert_eq!(imported["done"], 3, "{imported}");
    let linked = e.call(&ines, "linked", &json!({ "object": "Customer/crm:001A", "link": "orders" }));
    assert!(linked.to_string().contains("ORD-4471-SECRET"), "{linked}");
}

// The drop resolves into the right type, with leads exported with German columns and
// dated in the file's name, go into CRM's Lead, not a new type. Each column fills the field that means the same; Stage
// and Angelegt fill fields Lead.new didn't take, which a change lets it take, setting them as before when a row has
// none; the columns that fill nothing are offered as new fields in the model's words. A stage the lists know means
// Lead's own, one that means none is said and left empty unless the person chooses one.

const GERMAN_LEADS: &str = "Firma;Gewerk;Ort;Website;Telefon;E-Mail;Priorität;Stage;Tags;Quelle;Angelegt\n\
    Maler Sommer;Maler / Lackierer;Garching;www.sommer.example;089 1234567;info@sommer.example;hoch;neu;;eigenrecherche 01.12.2026 Paket A;01.12.2026\n\
    Huber Sanitär GmbH;Sanitär;München;www.huber.example;089 2345678;kontakt@huber.example;mittel;kein_interesse;;import;18.06.2026\n\
    Elektro Brandl;Elektriker;Freising;;08161 98765;;hoch;nicht_erreicht;;import;18.06.2026\n\
    Dachdeckerei Ott;Dachdecker;Erding;www.ott.example;08122 55555;ott@ott.example;niedrig;neu;warm;Empfehlung Nordhof (Mail an Jana, 2026-11-17);26.06.2026\n\
    Schreinerei Lang;Schreiner;Dachau;www.lang.example;08131 44444;lang@lang.example;hoch;rückruf;;website;03.07.2026\n\
    Malerbetrieb Kraus;Maler / Lackierer;München;;089 3456789;kraus@kraus.example;mittel;neu;;eigenrecherche;01.12.2026\n";

#[test]
fn on_maritime_german_leads_go_into_crms_lead_with_their_stage_and_day_and_a_stage_that_means_nothing_is_said() {
    let w = World::new("samples/maritime/model", "");
    w.change(json!({ "install_app": "crm", "joins": {} }));
    let live = w.live_model();
    let mut e = Engine::open(&live, &w.store).unwrap();
    let (fiona, clara) = (w.person(&mut e, "fiona"), w.person(&mut e, "clara"));
    let file = dropped("leads_2026-12-21.csv", GERMAN_LEADS);

    // The plan: into Lead, as the file's name says, with what each column fills.
    let plan = ok(import(&mut e, &fiona, file.clone()));
    assert_eq!((plan["into"].as_str(), plan["file"]["called"].as_str()), (Some("Lead"), Some("Leads")), "{plan}");
    assert!(plan.get("draft").is_none(), "{plan}");
    let checked = &plan["checked"];
    assert_eq!(checked["mapping"], json!({ "name": "Firma", "phone": "Telefon", "email": "E-Mail", "source": "Quelle" }));
    assert_eq!(checked["not_taken"], json!({ "stage": "Stage", "got_on": "Angelegt" }));
    let offered: Vec<&str> = checked["offered"].as_array().unwrap().iter().map(|o| o["label"].as_str().unwrap()).collect();
    assert_eq!(offered, ["Trade", "City", "Website", "Priority", "Tags"]);
    assert_eq!(checked["values"]["stage"], json!({ "neu": "new", "kein_interesse": "lost", "nicht_erreicht": null, "rückruf": null }));
    assert_eq!(checked["values"]["source"]["import"], Value::Null, "a source that means none is said: {checked}");
    assert_eq!(checked["values"]["source"]["eigenrecherche"], "outbound");
    assert_eq!(checked["counts"]["new"], 6, "{checked}");
    // Clara, without Build, sees the same matching; she can't let Lead take more, so only its parameters are filled.
    assert_eq!(ok(import(&mut e, &clara, file.clone()))["checked"]["mapping"], checked["mapping"]);

    // Fiona brings it in as the drop does: Lead.new is let take stage and got_on, and Priorität is added as Priority.
    let add = json!({ "add_fields": { "type": "Lead", "action": "new", "fields": [
        { "column": "Priorität", "label": "Priority", "kind": "enum", "choices": ["hoch", "mittel", "niedrig"] },
        { "column": "Stage", "field": "stage" },
        { "column": "Angelegt", "field": "got_on" },
    ] } });
    assert_eq!(manager::start_onboarding(&mut e, &clara, &w.worker(), &add)["error"], "not_a_model_manager");
    let started = manager::start_onboarding(&mut e, &fiona, &w.worker(), &add);
    assert_eq!(started["columns"], json!({ "priority": "Priorität", "stage": "Stage", "got_on": "Angelegt" }), "{started}");
    publish(&w, &mut e, &fiona, &started);
    let live = w.live_model();
    let mut e = Engine::open(&live, &w.store).unwrap();
    let fiona = w.person(&mut e, "fiona");

    // Matched again, Stage and Angelegt are parameters now. Rückruf is a callback, so Fiona says it's contacted.
    let mut go = file.clone();
    go["type"] = json!("Lead");
    let again = ok(import(&mut e, &fiona, go.clone()));
    assert_eq!(again["mapping"]["stage"], "Stage", "{again}");
    assert_eq!(again["not_taken"], json!({}));
    let mut columns = checked["mapping"].clone();
    for (field, column) in started["columns"].as_object().unwrap() {
        columns[field] = column.clone();
    }
    go["columns"] = columns;
    go["values"] = json!({ "stage": { "rückruf": "contacted" } });
    go["dry_run"] = json!(false);
    go["key"] = json!("german-leads");
    let imported = ok(import(&mut e, &fiona, go));
    assert_eq!(imported["done"], 6, "{imported}");
    let lead = |e: &mut Engine<'_>, name: &str| {
        let found = ok(e.call(&fiona, "query", &json!({ "type": "Lead", "filter": format!("name == '{name}'"), "fields": ["stage", "got_on", "source", "priority"] })));
        found["records"][0]["fields"].clone()
    };
    assert_eq!(lead(&mut e, "Maler Sommer"), json!({ "stage": "new", "got_on": "2026-12-01", "source": "outbound", "priority": "hoch" }));
    assert_eq!(lead(&mut e, "Huber Sanitär GmbH")["stage"], "lost");
    assert_eq!(lead(&mut e, "Huber Sanitär GmbH")["source"], Value::Null, "a source that means none is left empty");
    assert_eq!(lead(&mut e, "Schreinerei Lang")["stage"], "contacted", "as Fiona chose");
    assert_eq!(lead(&mut e, "Elektro Brandl")["stage"], "new", "a stage that means none leaves the action's own");
    assert_eq!(lead(&mut e, "Dachdeckerei Ott")["source"], "referral");

    // A lead made by hand still starts as new, today: the action does as it did when it isn't given them.
    let by_hand = made(&done(run(&mut e, &fiona, json!({ "type": "Lead" }), "new", json!({ "name": "Kai Berg" }), "kai")));
    let opened = e.call(&fiona, "open", &json!({ "object": by_hand }));
    assert_eq!(opened["properties"]["stage"], "new", "{opened}");
    assert!(opened["properties"]["got_on"].is_string(), "{opened}");
}

// Speed: a workspace that has just imported a few hundred rows stays quick. The rows are one import, not a
// decision each: every row is still its own `run_action` on the audit log with its retry key, but none of them lists
// as a decision, so Decisions, the Decision type's count and an agent's record don't grow with a file. Run it with
// `-- --nocapture` to see the numbers; the bounds are loose, so they hold in a debug build too.

/// A file of `rows` leads, as a firm's export would have them.
fn many_leads(rows: usize) -> String {
    let (cities, stages, sources) = (["Berlin", "Hamburg", "Leipzig", "Bremen", "Dresden"], ["Neu", "Kontakt", "Angebot", "Gewonnen"], ["Messe", "Web", "Empfehlung"]);
    let mut csv = String::from("Firma,E-Mail,Telefon,Ort,Stage,Quelle\n");
    for i in 0..rows {
        csv.push_str(&format!("Firma {i} GmbH,info{i}@firma{i}.example,0802{i:05},{},{},{}\n", cities[i % 5], stages[i % 4], sources[i % 3]));
    }
    csv
}

#[test]
fn on_crm_six_hundred_and_sixty_five_rows_import_as_one_import_and_decisions_and_agents_stay_quick() {
    use std::time::Instant;
    let w = World::new("samples/crm", CRM_CUSTOMERS);
    let live = w.live_model();
    let mut e = Engine::open(&live, &w.store).unwrap();
    let fiona = w.person(&mut e, "fiona");
    let file = dropped("prospects.csv", &many_leads(665));
    let mut drafting = file.clone();
    drafting["draft"] = json!(true);
    let draft = ok(import(&mut e, &fiona, drafting))["draft"].clone();
    assert_eq!(draft["type"], "Prospect", "{draft}");
    let started = manager::start_onboarding(&mut e, &fiona, &w.worker(), &json!({ "from_file": draft }));
    publish(&w, &mut e, &fiona, &started);
    let live = w.live_model();
    let mut e = Engine::open(&live, &w.store).unwrap();
    let fiona = w.person(&mut e, "fiona");
    let before = |e: &mut Engine<'_>| e.call(&fiona, "query", &json!({ "type": "Decision", "limit": 1, "fields": [] }))["total"].as_u64().unwrap();
    let decisions_before = before(&mut e);

    let mut go = file.clone();
    go["type"] = json!("Prospect");
    go["columns"] = started["columns"].clone();
    go["dry_run"] = json!(false);
    go["key"] = json!("prospects-1");
    let clock = Instant::now();
    let imported = ok(import(&mut e, &fiona, go));
    let import_ms = clock.elapsed().as_millis();
    assert_eq!(imported["done"], 665, "{} {}", imported["counts"], imported["problems"]);
    assert_eq!(count(&w, "Prospect"), 665);

    let timed = |e: &mut Engine<'_>, tool: &str, args: Value| {
        let clock = Instant::now();
        let answer = e.call(&fiona, tool, &args);
        assert!(answer.get("error").is_none(), "{answer}");
        (clock.elapsed().as_millis(), answer)
    };
    let (decision_ms, decisions) = timed(&mut e, "query", json!({ "type": "Decision", "limit": 1, "fields": [] }));
    let (agent_ms, _) = timed(&mut e, "query", json!({ "type": "Agent", "limit": 1, "fields": [] }));
    let (queue_ms, _) = timed(&mut e, "decisions", json!({ "limit": 0 }));
    let (decided_ms, _) = timed(&mut e, "decided", json!({}));
    println!("timing: import of 665 rows {import_ms} ms, query Decision {decision_ms} ms, query Agent {agent_ms} ms, decisions {queue_ms} ms, decided {decided_ms} ms");

    // Each row is still its own run of the create action, on the audit log with the file and its row, and its key.
    assert_eq!(w.count("SELECT count(*) FROM sepia.audit WHERE actor_id = 'fiona' AND tool = 'run_action' AND outcome = 'ok' AND args->>'reason' LIKE 'Imported from prospects.csv, row %'"), 665);
    assert_eq!(w.count("SELECT count(*) FROM sepia.runs WHERE run_key LIKE 'import:prospects-1:%'"), 665);
    // They were written together, in as few transactions as their chunks. A row that goes alone has one of its own.
    assert_eq!(w.count("SELECT count(DISTINCT xmin::text) FROM objects.\"Prospect\""), 3);
    let chain = sepia_engine::audit::verify(&mut w.client()).unwrap();
    assert!(chain.holds() && chain.chained >= 665, "{chain:?}");
    // But the import isn't 665 decisions.
    assert_eq!(decisions["total"].as_u64(), Some(decisions_before), "{decisions}");
    assert!(decision_ms < 2_000 && agent_ms < 2_000, "Decision {decision_ms} ms, Agent {agent_ms} ms");
    // The import's own time is printed rather than held to a line: it's round trips to the store, and on a shared
    // machine those vary several times over from one run to the next.
}

// Messy files and other languages.

/// An import never says a row was saved when it wasn't. A row the store refuses only as its chunk commits, and one whose
/// refusal can't be put on the audit log, each cost only themselves, and what's counted as made is what's there. Before,
/// a line that couldn't be logged lost its whole chunk while Postgres answered the commit without an error, and every
/// row in it was still counted.
#[test]
fn on_maritime_a_row_that_cant_be_saved_or_logged_costs_only_itself_and_only_what_committed_is_counted() {
    let w = World::new("samples/maritime/model", "");
    w.change(json!({ "install_app": "crm", "joins": {} }));
    let live = w.live_model();
    let mut e = Engine::open(&live, &w.store).unwrap();
    let fiona = w.person(&mut e, "fiona");
    // One name is refused as the transaction commits, one as it's written, and that one's refusal can't be logged.
    w.client()
        .batch_execute(
            "CREATE FUNCTION no_late() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN IF NEW.name = 'Person 30' THEN RAISE EXCEPTION 'late'; END IF; RETURN NULL; END $$;
             CREATE CONSTRAINT TRIGGER no_late AFTER INSERT ON objects.\"Lead\" DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION no_late();
             CREATE FUNCTION no_now() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN IF NEW.name = 'Person 60' THEN RAISE EXCEPTION 'now'; END IF; RETURN NEW; END $$;
             CREATE TRIGGER no_now BEFORE INSERT ON objects.\"Lead\" FOR EACH ROW EXECUTE FUNCTION no_now();
             CREATE FUNCTION no_line() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN IF NEW.args->'params'->>'name' = 'Person 60' THEN RAISE EXCEPTION 'line'; END IF; RETURN NEW; END $$;
             CREATE TRIGGER no_line BEFORE INSERT ON sepia.audit FOR EACH ROW EXECUTE FUNCTION no_line();",
        )
        .unwrap();
    let mut csv = String::from("Name,Email\n");
    for i in 0..90 {
        csv.push_str(&format!("Person {i},p{i}@x.example\n"));
    }
    let mut go = dropped("leads.csv", &csv);
    go["type"] = json!("Lead");
    go["dry_run"] = json!(false);
    go["key"] = json!("counted");
    let imported = ok(import(&mut e, &fiona, go));
    let refused: Vec<u64> = imported["refusals"].as_array().unwrap().iter().map(|r| r["row"].as_u64().unwrap()).collect();
    assert_eq!((imported["done"].as_i64(), imported["refused"].as_u64(), refused), (Some(count(&w, "Lead")), Some(2), vec![32, 62]), "{imported}");
    assert_eq!(imported["done"], 88);
    // Each row made has its line on the audit log, and the chain of it holds.
    assert_eq!(w.count("SELECT count(*) FROM sepia.audit WHERE tool = 'run_action' AND outcome = 'ok' AND args->>'reason' LIKE 'Imported from leads.csv, row %'"), 88);
}

/// A change to the model published while a file goes in stops it after the rows saved so far, rather than refusing every
/// row after it. Asked again with the same key, the new model brings in the rest, and no row twice.
#[test]
fn on_maritime_a_change_published_during_an_import_stops_it_and_the_same_key_brings_in_the_rest() {
    let w = World::new("samples/maritime/model", "");
    w.change(json!({ "install_app": "crm", "joins": {} }));
    let live = w.live_model();
    let mut e = Engine::open(&live, &w.store).unwrap();
    let fiona = w.person(&mut e, "fiona");
    // The store moves to another model as a row past the first chunk is written.
    w.client()
        .batch_execute(
            "INSERT INTO sepia.model_versions (version, language, model) VALUES ('another', '0.1', '{}');
             CREATE FUNCTION moves() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN IF NEW.name = 'Person 210' THEN INSERT INTO sepia.syncs (version) VALUES ('another'); END IF; RETURN NULL; END $$;
             CREATE TRIGGER moves AFTER INSERT ON objects.\"Lead\" FOR EACH ROW EXECUTE FUNCTION moves();",
        )
        .unwrap();
    let mut csv = String::from("Name,Email\n");
    for i in 0..250 {
        csv.push_str(&format!("Person {i},p{i}@x.example\n"));
    }
    let mut go = dropped("leads.csv", &csv);
    go["type"] = json!("Lead");
    go["dry_run"] = json!(false);
    go["key"] = json!("moved");
    let stopped = ok(import(&mut e, &fiona, go.clone()));
    // The rows of the chunk it came in went with it, so nothing is saved by the model before.
    let done = count(&w, "Lead");
    assert!((1..210).contains(&done), "{done}");
    assert_eq!((stopped["done"].as_i64(), stopped["refused"].as_i64(), stopped["stopped"]["row"].as_i64()), (Some(done), Some(0), Some(done + 2)), "{stopped}");

    // The server has taken up the store's model.
    w.client().batch_execute("DROP TRIGGER moves ON objects.\"Lead\"").unwrap();
    let rest = ok(import(&mut e, &fiona, go));
    assert_eq!((rest["done"].as_i64(), rest["counts"]["duplicate"].as_i64(), rest.get("stopped")), (Some(250 - done), Some(done), None), "{rest}");
    assert_eq!(count(&w, "Lead"), 250);
}

/// Rows written together keep every rule that must hold, whether it reads the new record alone or others with it. The
/// row that would break one is refused by itself, with the rule's refusal, and the rest are made.
#[test]
fn on_maritime_a_row_that_would_break_a_rule_is_refused_by_itself() {
    let w = World::new("samples/maritime/model", "");
    w.change(json!({ "install_app": "crm", "joins": {} }));
    let mut inputs = sepia_ontology::read_dir(&w.live).unwrap();
    for (ty, must) in [("Lead", "name != 'Person 30'"), ("Client", "size(contacts) <= 2")] {
        let at = inputs.ontology.find(&format!("\n  {ty}:\n")).unwrap();
        let actions = at + inputs.ontology[at..].find("\n    actions:\n").unwrap();
        inputs.ontology.insert_str(actions, &format!("\n    rules:\n      held_to:\n        kind: invariant\n        must: \"{must}\"\n        meaning: \"For this test.\""));
    }
    let live = sepia_ontology::compile_full(&inputs).unwrap_or_else(|o| panic!("{:#?}", o.errors));
    w.client().batch_execute(&format!("INSERT INTO sepia.model_versions (version, language, model) VALUES ('{0}', '0.1', '{{}}'); INSERT INTO sepia.syncs (version) VALUES ('{0}')", live.version)).unwrap();
    let mut e = Engine::open(&live, &w.store).unwrap();
    let fiona = w.person(&mut e, "fiona");
    let mut go = |ty: &str, csv: String| {
        let mut file = dropped(&format!("{ty}.csv"), &csv);
        file["type"] = json!(ty);
        file["dry_run"] = json!(false);
        file["key"] = json!(ty);
        let imported = ok(import(&mut e, &fiona, file));
        let refused: Vec<Value> = imported["refusals"].as_array().unwrap().iter().map(|r| json!([r["row"], r["error"]])).collect();
        (imported["done"].as_i64().unwrap(), json!(refused))
    };
    let leads: String = (0..60).map(|i| format!("Person {i},p{i}@x.example\n")).collect();
    assert_eq!(go("Lead", format!("Name,Email\n{leads}")), (59, json!([[32, "breaks_a_rule"]])));
    assert_eq!(go("Client", "Name\nAcme\nBolt\n".to_string()), (2, json!([])));
    let contacts = "Name,Client\nAda,Acme\nBo,Acme\nCy,Acme\nDi,Bolt\n";
    assert_eq!(go("Contact", contacts.to_string()), (3, json!([[4, "breaks_a_rule"]])));
    assert_eq!((count(&w, "Lead"), count(&w, "Contact"), w.count("SELECT count(*) FROM sepia.links WHERE from_type = 'Contact'")), (59, 3, 3));
}
