//! Apps: CRM, the first pack, in `samples/apps/crm`, installed into three samples' live
//! models as changes, through the manager as Build's Apps does. On unseen its `Client` links to unseen's `Customer`; on
//! crm it takes `Customer` over from its sources and installs its `Opportunity` as `Deal`, since crm has an
//! `Opportunity` of its own; on maritime it's added as it is, and rolled back. Its views are read through the guard at
//! each reader's clearance, and an app.yaml that names what the model doesn't have is refused with what to fix. Nothing
//! here knows any of the samples' businesses beyond the type a join names.
//!
//! The unseen test syncs the real sample, copied from the sample ERP as the mail tests copy it. crm's and maritime's
//! stores are seeded with only their models, and crm's with three customers, as a sync would have left them. Needs the
//! containers from `docker compose up` in `deploy/`.
//!
//! Rosa manages Sepia and looks after the model, cleared for everything. Fiona is a senior, at confidential in every
//! compartment. Clara is at internal, and Paul at public, with no compartment.

use crate::mail::{ERP_ADMIN, repo, run_worker, source};
use crate::store;
use postgres::{Client, NoTls};
use sepia_engine::{Actor, Engine, actors, manager};
use sepia_ontology::{Compiled, compile_full, read_dir};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

fn python() -> String {
    std::env::var("SEPIA_PYTHON").unwrap_or_else(|_| "python".to_string())
}

/// crm's customers, as its last sync left them: one from sales, one from billing, and one in both.
pub(crate) const CRM_CUSTOMERS: &str = r#"
INSERT INTO objects."Customer" (_id, _source, _first_sync, _last_change, name, account_number, email, country, sales_id) VALUES
  ('crm:001A', 'crm', 1, 1, 'Acme', 'AC-1', 'ap@acme.example', 'US', '001A'),
  ('crm:001B', 'crm', 1, 1, 'Bolt', 'BO-2', 'pay@bolt.example', 'DE', '001B');
INSERT INTO objects."Customer" (_id, _source, _first_sync, _last_change, name, email, country, billing_id) VALUES
  ('billing:cus_D', 'billing', 1, 1, 'Dune', 'hi@dune.example', 'FR', 'cus_D');
"#;

/// One sample's live model in a folder of the test's own, which publishing writes, and its store.
pub(crate) struct World {
    /// The store's database.
    pub(crate) name: String,
    pub(crate) store: String,
    pub(crate) live: PathBuf,
    tokens: Vec<(String, String)>,
}

impl World {
    /// `model` is the sample's model folder. unseen's store is synced from its source; any other is seeded with the
    /// model's tables and `data`.
    pub(crate) fn new(model: &str, data: &str) -> Self {
        let model = repo().join(model);
        let compiled = compile_full(&read_dir(&model).unwrap()).unwrap_or_else(|o| panic!("{} doesn't compile: {:#?}", model.display(), o.errors));
        let suite = "apps".to_string();
        let (name, store) = if model.ends_with("unseen/model") {
            let source = source();
            let template = store::template(&suite, &format!("unseen\n{}\n{source}", compiled.version), |dsn| {
                let (erp_name, erp) = store::copy_at(ERP_ADMIN, "apps_erp", &source);
                let raw = std::env::temp_dir().join(format!("{erp_name}-raw"));
                run_worker("sync", &model, dsn, &["--raw", &raw.to_string_lossy()], &[("SEPIA_SOURCE_ERP_DSN", &erp)]);
                let _ = std::fs::remove_dir_all(&raw);
                store::drop_at(ERP_ADMIN, &erp_name);
            });
            store::copy(&suite, &template)
        } else {
            let data = format!(
                "INSERT INTO sepia.model_versions (version, language, model) VALUES ('{v}', '0.1', '{{}}'); INSERT INTO sepia.syncs (version) VALUES ('{v}');{data}",
                v = compiled.version
            );
            store::seeded(&suite, &compiled.ontology, &data)
        };
        let live = std::env::temp_dir().join(format!("{name}-live"));
        let _ = std::fs::remove_dir_all(&live);
        copy_model(&model, &live);
        let mut world = Self { name, store, live, tokens: Vec::new() };
        let mut client = world.client();
        let all = compiled.ontology.compartments.clone();
        for (id, level, compartments) in [("rosa", "restricted", all.clone()), ("fiona", "confidential", all.clone()), ("clara", "internal", vec![]), ("paul", "public", vec![])] {
            let token = actors::add(&mut client, &compiled.ontology, id, "person", level, &compartments, None).unwrap();
            world.tokens.push((id.to_string(), token));
        }
        client.execute("INSERT INTO sepia.roles (id, name, spaces) VALUES ('model', 'Looks after the model', '{build,explore}') ON CONFLICT (id) DO NOTHING", &[]).unwrap();
        client.execute("UPDATE sepia.actors SET role = 'model' WHERE id IN ('rosa', 'fiona')", &[]).unwrap();
        world
    }

    pub(crate) fn client(&self) -> Client {
        Client::connect(&self.store, NoTls).unwrap()
    }

    pub(crate) fn worker(&self) -> manager::Worker {
        manager::Worker { program: PathBuf::from(env!("CARGO_BIN_EXE_sepia-worker")), python: Some(python()), store: self.store.clone(), model_dir: self.live.clone(), drafts_dir: Some(self.live.with_extension("drafts")) }
    }

    pub(crate) fn live_model(&self) -> Compiled {
        compile_full(&read_dir(&self.live).unwrap()).unwrap_or_else(|o| panic!("the live model doesn't compile: {:#?}", o.errors))
    }

    pub(crate) fn person(&self, e: &mut Engine<'_>, id: &str) -> Actor {
        let token = &self.tokens.iter().find(|(who, _)| who == id).unwrap().1;
        e.authenticate(token).unwrap()
    }

    /// Adds another person at a level and in compartments, as an admin does in Settings.
    pub(crate) fn add_person(&mut self, id: &str, level: &str, compartments: &[String]) {
        let live = self.live_model();
        let token = actors::add(&mut self.client(), &live.ontology, id, "person", level, compartments, None).unwrap();
        self.tokens.push((id.to_string(), token));
    }

    pub(crate) fn count(&self, sql: &str) -> i64 {
        self.client().query_one(sql, &[]).unwrap().get(0)
    }

    /// Rosa starts an app change through the manager, reads it in Changes, approves every part and publishes it.
    pub(crate) fn change(&self, body: Value) -> (Value, Value) {
        let before = self.live_model();
        let mut e = Engine::open(&before, &self.store).unwrap();
        let rosa = self.person(&mut e, "rosa");
        let started = manager::start_onboarding(&mut e, &rosa, &self.worker(), &body);
        let name = started["name"].as_str().unwrap_or_else(|| panic!("{started}")).to_string();
        assert_eq!((started["state"].as_str(), started["kind"].as_str()), (Some("drafted"), Some("app")), "{started}");
        // It waits in Changes, like any change, with its parts to review.
        let changes = e.call(&rosa, "changes", &json!({}));
        assert!(changes["waiting"].as_array().unwrap_or_else(|| panic!("{changes}")).iter().any(|c| c["name"] == name.as_str()), "{changes}");
        let read = e.call(&rosa, "change", &json!({ "name": name }));
        assert!(read.get("error").is_none(), "{read}");
        let approved = manager::onboarding_step(&mut e, &rosa, &self.worker(), &name, &json!({ "do": "approve" }));
        assert!(approved.get("error").is_none(), "{approved}");
        let published = manager::onboarding_step(&mut e, &rosa, &self.worker(), &name, &json!({ "do": "publish" }));
        assert!(published.get("error").is_none(), "{published}");
        (read, published)
    }
}

impl Drop for World {
    fn drop(&mut self) {
        store::drop(&self.name);
        let _ = std::fs::remove_dir_all(&self.live);
        let _ = std::fs::remove_dir_all(self.live.with_extension("drafts"));
    }
}

/// Copies a model folder: its ontology, bindings and connectors, which is all publishing reads. An empty workspace has
/// no bindings yet.
fn copy_model(from: &Path, to: &Path) {
    std::fs::create_dir_all(to.join("connectors")).unwrap();
    for file in ["ontology.yaml", "bindings.yaml", "transforms.yaml"] {
        if file == "ontology.yaml" || from.join(file).exists() {
            std::fs::copy(from.join(file), to.join(file)).unwrap();
        }
    }
    for entry in std::fs::read_dir(from.join("connectors")).into_iter().flatten().flatten() {
        if entry.path().extension().is_some_and(|e| e == "yaml") {
            std::fs::copy(entry.path(), to.join("connectors").join(entry.file_name())).unwrap();
        }
    }
}

/// Runs an action, as a person at the screen does.
pub(crate) fn run(e: &mut Engine<'_>, who: &Actor, target: Value, action: &str, params: Value, key: &str) -> Value {
    let mut args = json!({ "action": action, "params": params, "reason": "Working the pipeline.", "key": key });
    for (name, value) in target.as_object().unwrap() {
        args[name] = value.clone();
    }
    e.call(who, "run_action", &args)
}

pub(crate) fn done(ran: Value) -> Value {
    assert_eq!(ran["state"], "done", "{ran}");
    ran
}

/// The object a run made.
pub(crate) fn made(ran: &Value) -> String {
    ran["changed"].as_array().unwrap().iter().find(|c| c["created"] == true).and_then(|c| c["object"].as_str()).unwrap_or_else(|| panic!("{ran}")).to_string()
}

pub(crate) fn apps(e: &mut Engine<'_>, who: &Actor) -> Value {
    let read = e.call(who, "apps", &json!({}));
    assert!(read.get("error").is_none(), "{read}");
    read
}

fn entry<'v>(app: &'v Value, name: &str) -> &'v Value {
    app["entries"].as_array().unwrap().iter().find(|e| e["name"] == name).unwrap_or_else(|| panic!("no {name} in {app}"))
}

fn paths(entry: &Value, key: &str) -> Vec<String> {
    entry[key].as_array().unwrap().iter().map(|c| c["path"].as_str().or(c["name"].as_str()).unwrap().to_string()).collect()
}

#[test]
fn on_unseen_crm_installs_as_a_change_links_its_client_to_customer_and_uninstalls_as_one() {
    let w = World::new("samples/unseen/model", "");
    let (read, published) = w.change(json!({ "install_app": "crm", "joins": { "Client": { "link": "Customer" } } }));
    assert_eq!(read["title"], "Install CRM", "Changes names the app it installs");
    // The change is reviewed part by part: every type it adds is new, and the link is part of Client's.
    let parts = read["parts"].to_string();
    for part in ["Lead", "Client", "Contact", "Opportunity", "Interaction", "Opportunity.set_stage", "Client.link_customer"] {
        assert!(parts.contains(&format!("\"{part}\"")), "{part} isn't a part: {parts}");
    }
    assert!(published["applied"]["owned_types"].to_string().contains("Opportunity"), "{published}");

    let live = w.live_model();
    assert_eq!(live.ontology.object_types["Client"].links["customer"].to, "Customer");
    let mut e = Engine::open(&live, &w.store).unwrap();
    let (rosa, fiona) = (w.person(&mut e, "rosa"), w.person(&mut e, "fiona"));
    // Its types are on the model map, and the change is on the record as one of the model's versions.
    let map = e.call(&rosa, "model_map", &json!({}));
    assert!(map.to_string().contains("\"Opportunity\"") && map.to_string().contains("\"Customer\""), "{map}");

    // Its views, as the app's place reads them, at Fiona's clearance.
    let read = apps(&mut e, &fiona);
    let crm = &read["apps"][0];
    assert_eq!((crm["app"].as_str(), crm["name"].as_str(), crm["icon"].as_str()), (Some("crm"), Some("CRM"), Some("address_book")), "{read}");
    let tabs: Vec<&str> = crm["entries"].as_array().unwrap().iter().map(|e| e["name"].as_str().unwrap()).collect();
    assert_eq!(tabs, ["overview", "leads", "opportunities", "closing", "documents", "clients"]);
    let opportunities = entry(crm, "opportunities");
    assert_eq!(paths(opportunities, "columns"), ["name", "client", "stage", "amount", "margin", "close_on", "owner", "last_touched_on"]);
    let stage = opportunities["columns"].as_array().unwrap().iter().find(|c| c["path"] == "stage").unwrap();
    assert_eq!((stage["kind"].as_str(), stage["values"][3].as_str()), (Some("enum"), Some("won")), "{stage}");
    assert_eq!(opportunities["columns"][1]["to"], "Client");
    assert_eq!(crm["suggested_agents"][0]["id"], "follow_up", "its suggested agent is offered");

    // A lead becomes a client, linked to one of unseen's customers, so the customer shows it.
    let lead = made(&done(run(&mut e, &fiona, json!({ "type": "Lead" }), "new", json!({ "name": "Petra Holm", "company": "Holm Werkzeuge" }), "lead-1")));
    let ran = done(run(&mut e, &fiona, json!({ "object": lead }), "make_client", json!({}), "convert-1"));
    let client = made(&ran);
    assert_eq!(e.call(&fiona, "open", &json!({ "object": lead }))["properties"]["stage"], "converted");
    let customer: String = w.client().query_one("SELECT _id FROM objects.\"Customer\" WHERE _level <= 1 ORDER BY _id LIMIT 1", &[]).unwrap().get(0);
    done(run(&mut e, &fiona, json!({ "object": client }), "link_customer", json!({ "customer": format!("Customer/{customer}") }), "link-1"));
    let linked = e.call(&fiona, "query", &json!({ "type": "Customer", "filter": "client != null", "fields": ["name", "client.name"] }));
    assert_eq!(linked["total"], 1, "{linked}");
    assert!(linked.to_string().contains("Holm Werkzeuge"), "{linked}");

    // An opportunity that's gone quiet raises CRM's signal, and moving a big one waits for a manager's approval.
    let big = made(&done(run(
        &mut e,
        &fiona,
        json!({ "type": "Opportunity" }),
        "new",
        json!({ "name": "New shop", "client": client, "amount": { "amount": 48000, "currency": "EUR" }, "stage_since": "2020-03-01" }),
        "opp-1",
    )));
    let quiet = w.count(&format!("SELECT count(*) FROM sepia.flags WHERE object_type = 'Opportunity' AND object_id = '{}' AND rule = 'gone_quiet' AND closed_at IS NULL", &big["Opportunity/".len()..]));
    assert_eq!(quiet, 1, "the quiet opportunity raised no signal");
    let waiting = run(&mut e, &fiona, json!({ "object": big }), "set_stage", json!({ "stage": "won" }), "stage-1");
    assert!(waiting.get("error").is_none() && waiting["state"] != "done", "over 30,000 EUR it waits for approval: {waiting}");
    let small = made(&done(run(&mut e, &fiona, json!({ "type": "Opportunity" }), "new", json!({ "name": "Logo", "client": client, "amount": { "amount": 900, "currency": "EUR" } }), "opp-2")));
    done(run(&mut e, &fiona, json!({ "object": small }), "set_stage", json!({ "stage": "proposal" }), "stage-2"));

    // Uninstalling is a change too. Its types go, their records stay, and unseen's customers are as they were.
    drop(e);
    let customers = w.count("SELECT count(*) FROM objects.\"Customer\"");
    let (read, _) = w.change(json!({ "uninstall_app": "crm" }));
    assert_eq!(read["title"], "Uninstall CRM");
    let removed = read["parts"].as_array().unwrap().iter().filter(|p| p["change"] == "removed").count();
    assert!(removed >= 5, "uninstalling takes CRM's types out, part by part: {read}");
    let live = w.live_model();
    assert!(!live.ontology.object_types.contains_key("Lead") && !live.ontology.object_types.contains_key("Client"));
    assert!(live.ontology.object_types.contains_key("Customer"));
    assert_eq!(w.count("SELECT count(*) FROM objects.\"Lead\""), 1, "uninstalling dropped rows Sepia kept");
    assert_eq!(w.count("SELECT count(*) FROM objects.\"Opportunity\""), 2);
    assert_eq!(w.count("SELECT count(*) FROM objects.\"Customer\""), customers);
    let mut e = Engine::open(&live, &w.store).unwrap();
    let fiona = w.person(&mut e, "fiona");
    assert_eq!(apps(&mut e, &fiona)["apps"], json!([]));
    // Both changes are on the audit log, as Rosa's.
    assert_eq!(w.count("SELECT count(*) FROM sepia.audit WHERE actor_id = 'rosa' AND tool = 'manager.onboarding.app' AND outcome = 'ok'"), 2);
}

#[test]
fn on_crm_crm_takes_over_customer_from_its_sources_so_a_sync_no_longer_writes_it() {
    let w = World::new("samples/crm", CRM_CUSTOMERS);
    let before = w.live_model();
    assert!(!sepia_schema::owned_types(&before.ontology, before.bindings.as_ref()).contains("Customer"));
    let (read, published) = w.change(json!({ "install_app": "crm", "joins": { "Client": { "take_over": "Customer" }, "Opportunity": { "as": "Deal" } } }));
    // The takeover is a part of the change: Customer is changed, and its bindings go.
    let customer = read["parts"].as_array().unwrap().iter().find(|p| p["part"] == "Customer").unwrap_or_else(|| panic!("{read}"));
    assert_eq!(customer["change"], "changed", "{customer}");
    assert!(published["applied"]["owned_types"].to_string().contains("Customer"), "{published}");

    // Sepia owns Customer now, so a sync no longer writes it, and the rows the store held are where it starts.
    let live = w.live_model();
    assert!(sepia_schema::owned_types(&live.ontology, live.bindings.as_ref()).contains("Customer"));
    assert!(!live.bindings.as_ref().unwrap().bindings.iter().any(|b| b.object_type == "Customer"));
    assert!(live.bindings.as_ref().unwrap().bindings.iter().any(|b| b.object_type == "Invoice"), "the other types are still read");
    assert_eq!(w.count("SELECT count(*) FROM objects.\"Customer\""), 3);
    assert_eq!(live.ontology.object_types["Deal"].links["customer"].to, "Customer");
    assert!(live.ontology.object_types.contains_key("Opportunity"), "crm's own opportunities stay as they are");

    // The app's views name the types as they were installed, and CRM's moves work on the customers taken over.
    let mut e = Engine::open(&live, &w.store).unwrap();
    let fiona = w.person(&mut e, "fiona");
    let read = apps(&mut e, &fiona);
    let crm = &read["apps"][0];
    assert_eq!((entry(crm, "clients")["type"].as_str(), entry(crm, "opportunities")["type"].as_str()), (Some("Customer"), Some("Deal")), "{read}");
    assert_eq!(paths(entry(crm, "opportunities"), "columns")[1], "customer");
    assert_eq!(crm["types"]["Client"], "Customer");
    done(run(&mut e, &fiona, json!({ "object": "Customer/crm:001A" }), "edit", json!({ "vat_id": "US-123", "city": "Austin" }), "edit-1"));
    let opened = e.call(&fiona, "open", &json!({ "object": "Customer/crm:001A" }));
    assert_eq!((opened["properties"]["vat_id"].as_str(), opened["properties"]["name"].as_str()), (Some("US-123"), Some("Acme")), "{opened}");
    let deal = made(&done(run(&mut e, &fiona, json!({ "type": "Deal" }), "new", json!({ "name": "Rollout", "customer": "Customer/crm:001A" }), "deal-1")));
    let theirs = e.call(&fiona, "query", &json!({ "type": "Customer", "filter": "count(deals) > 0", "fields": ["name"] }));
    assert_eq!(theirs["total"], 1, "{theirs}");
    assert!(deal.starts_with("Deal/"));

    // Uninstalled, CRM's Deal goes and Customer stays Sepia's, with its rows and without what CRM added.
    drop(e);
    w.change(json!({ "uninstall_app": "crm" }));
    let live = w.live_model();
    assert!(!live.ontology.object_types.contains_key("Deal"));
    assert!(!live.ontology.object_types["Customer"].properties.contains_key("vat_id"));
    assert!(sepia_schema::owned_types(&live.ontology, live.bindings.as_ref()).contains("Customer"));
    assert_eq!(w.count("SELECT count(*) FROM objects.\"Customer\""), 3);
}

#[test]
fn on_maritime_crm_installs_as_it_is_and_rolling_it_back_keeps_its_rows() {
    let w = World::new("samples/maritime/model", "");
    w.change(json!({ "install_app": "crm" }));
    let live = w.live_model();
    let mut e = Engine::open(&live, &w.store).unwrap();
    let fiona = w.person(&mut e, "fiona");
    assert_eq!(apps(&mut e, &fiona)["apps"][0]["entries"].as_array().unwrap().len(), 6);
    done(run(&mut e, &fiona, json!({ "type": "Lead" }), "new", json!({ "name": "Kestrel Shipping" }), "lead-1"));
    // The install is the latest version, so rolling it back is uninstalling it.
    let rosa = w.person(&mut e, "rosa");
    let releases: i32 = w.client().query_one("SELECT max(number) FROM sepia.model_releases", &[]).unwrap().get(0);
    let back = manager::start_onboarding(&mut e, &rosa, &w.worker(), &json!({ "roll_back": releases - 1, "reason": "Not yet." }));
    assert!(back["published"].get("error").is_none() && !back["published"].is_null(), "{back}");
    let rolled = w.live_model();
    assert!(!rolled.ontology.object_types.contains_key("Lead"));
    assert_eq!(w.count("SELECT count(*) FROM objects.\"Lead\""), 1, "rolling back dropped a row Sepia kept");
    let mut e = Engine::open(&rolled, &w.store).unwrap();
    let fiona = w.person(&mut e, "fiona");
    assert_eq!(apps(&mut e, &fiona)["apps"], json!([]));
}

/// Starts an install from the command line, as the manager does, with a pack of the test's own.
fn install_from(w: &World, pack: &Path, joins: &str) -> Value {
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_sepia-worker"))
        .args(["onboard", "start", "app_broken", "--from", &w.live.to_string_lossy(), "--install-app", &pack.to_string_lossy(), "--joins", joins, "--by", "rosa"])
        .env("SEPIA_STORE", &w.store)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&output.stdout);
    text.lines().rev().find_map(|l| serde_json::from_str(l).ok()).unwrap_or_else(|| panic!("the worker said nothing: {text}"))
}

#[test]
fn an_app_yaml_that_names_what_the_model_doesnt_have_is_refused_with_what_to_fix() {
    let w = World::new("samples/maritime/model", "");
    let broken = std::env::temp_dir().join(format!("{}-packs", w.name)).join("crm");
    std::fs::create_dir_all(&broken).unwrap();
    std::fs::copy(repo().join("samples/apps/crm/ontology.yaml"), broken.join("ontology.yaml")).unwrap();
    let app = std::fs::read_to_string(repo().join("samples/apps/crm/app.yaml")).unwrap();
    std::fs::write(broken.join("app.yaml"), app.replace("columns: [name, client, stage", "columns: [name, clients, stage").replace("actions: [new, make_client, log_call", "actions: [new, convert, log_call")).unwrap();
    let refused = install_from(&w, &broken, "{}");
    let message = refused["errors"][0]["message"].as_str().unwrap_or_else(|| panic!("{refused}"));
    assert!(message.contains("The view `opportunities` has the column `clients`, but Opportunity has no `clients`"), "{message}");
    assert!(message.contains("The view `leads` shows the action `convert`, which Lead doesn't have"), "{message}");
    assert!(message.contains("Fix it in the app's files"), "{message}");
    // A view of the wrong kind is refused for what it is, whatever the model.
    std::fs::write(broken.join("app.yaml"), app.replace("view: table", "view: diary")).unwrap();
    let refused = install_from(&w, &broken, "{}");
    assert!(refused.to_string().contains("view: table"), "{refused}");
    // A join that names a type the model doesn't have says so.
    std::fs::write(broken.join("app.yaml"), &app).unwrap();
    let refused = install_from(&w, &broken, r#"{"Client": {"link": "Customer"}}"#);
    assert!(refused.to_string().contains("the model has no type of that name"), "{refused}");
    let _ = std::fs::remove_dir_all(broken.parent().unwrap());
    assert_eq!(w.count("SELECT count(*) FROM sepia.onboardings"), 0, "nothing was started");

    // Only whoever may manage and has Build installs, and an app Sepia doesn't have is named as missing.
    let live = w.live_model();
    let mut e = Engine::open(&live, &w.store).unwrap();
    let (rosa, fiona) = (w.person(&mut e, "rosa"), w.person(&mut e, "fiona"));
    let refused = manager::start_onboarding(&mut e, &fiona, &w.worker(), &json!({ "install_app": "crm" }));
    assert_eq!(refused["error"], "not_an_app_manager", "{refused}");
    assert_eq!(w.count("SELECT count(*) FROM sepia.audit WHERE actor_id = 'fiona' AND tool = 'manager.onboarding.app' AND outcome = 'refused'"), 1);
    let missing = manager::start_onboarding(&mut e, &rosa, &w.worker(), &json!({ "install_app": "erp" }));
    assert_eq!(missing["error"], "no_such_app", "{missing}");
    // The store lists CRM for Rosa, and for nobody else.
    let store = manager::app_store(&mut e, &rosa);
    assert!(store["apps"].as_array().unwrap().iter().any(|a| a["app"] == "crm" && a["installed"].is_null()), "{store}");
    assert_eq!(manager::app_store(&mut e, &fiona)["error"], "not_an_app_manager");
}

/// The guard: what someone isn't cleared for in an app is never in its views, nor counted. Clara, at internal, sees
/// CRM's tabs without the margin column or the button that sets it; Paul, at public, can read none of CRM's types, so
/// for him there's no CRM at all. Fiona, at confidential, sees both.
#[test]
fn whoever_isnt_cleared_for_a_type_or_property_in_an_app_never_sees_it_in_its_views_nor_counted() {
    let w = World::new("samples/maritime/model", "");
    w.change(json!({ "install_app": "crm" }));
    let live = w.live_model();
    let mut e = Engine::open(&live, &w.store).unwrap();
    let (fiona, clara, paul) = (w.person(&mut e, "fiona"), w.person(&mut e, "clara"), w.person(&mut e, "paul"));

    let hers = apps(&mut e, &fiona);
    let opportunities = entry(&hers["apps"][0], "opportunities");
    assert!(paths(opportunities, "columns").contains(&"margin".to_string()));
    assert!(paths(opportunities, "actions").contains(&"set_margin".to_string()));

    let clara_reads = apps(&mut e, &clara);
    let crm = &clara_reads["apps"][0];
    assert_eq!(crm["entries"].as_array().unwrap().len(), 6, "{clara_reads}");
    let opportunities = entry(crm, "opportunities");
    assert_eq!(paths(opportunities, "columns"), ["name", "client", "stage", "amount", "close_on", "owner", "last_touched_on"]);
    assert_eq!(paths(opportunities, "actions"), ["new", "set_stage", "edit", "log_interaction"]);
    // Nothing says a column or a button was left out.
    assert!(!clara_reads.to_string().contains("margin"), "{clara_reads}");

    let pauls = apps(&mut e, &paul);
    assert_eq!(pauls, json!({ "apps": [] }));
    let refused = e.call(&paul, "apps", &json!({ "app": "crm" }));
    assert_eq!(refused["error"], "not_found", "{refused}");
    assert!(!refused.to_string().contains("CRM") && !refused.to_string().contains("Opportunit"), "{refused}");
    // Every read is on the audit log.
    assert_eq!(w.count("SELECT count(*) FROM sepia.audit WHERE tool = 'apps' AND actor_id IN ('fiona', 'clara', 'paul')"), 4);
}

/// A widget of an overview, by its label.
fn widget<'v>(overview: &'v Value, label: &str) -> &'v Value {
    overview["widgets"].as_array().unwrap().iter().find(|w| w["label"] == label).unwrap_or_else(|| panic!("no {label} in {overview}"))
}

fn labels(overview: &Value) -> Vec<String> {
    overview["widgets"].as_array().unwrap().iter().map(|w| w["label"].as_str().unwrap().to_string()).collect()
}

fn amount(value: &Value) -> f64 {
    value["amount"].as_f64().or(value.as_f64()).unwrap_or_else(|| panic!("not an amount: {value}"))
}

/// The guard, on CRM's Overview tab: a widget over what someone isn't cleared for isn't there for them, with no
/// trace, and the others in its row widen to fill it; a record above them isn't in any number, bar or row; and someone
/// who can read none of it has no tab. Clara, at internal, isn't cleared for an opportunity's margin, which is
/// confidential, nor for the opportunity raised to confidential here. Fiona is.
#[test]
fn an_overview_shows_no_widget_over_what_its_reader_cant_read_nor_counts_a_record_above_them() {
    let w = World::new("samples/maritime/model", "");
    w.change(json!({ "install_app": "crm" }));
    let live = w.live_model();
    let mut e = Engine::open(&live, &w.store).unwrap();
    let (fiona, clara, paul) = (w.person(&mut e, "fiona"), w.person(&mut e, "clara"), w.person(&mut e, "paul"));
    let days_ago: String = w.client().query_one("SELECT to_char(current_date - 10, 'YYYY-MM-DD')", &[]).unwrap().get(0);
    let eur = |n: i64| json!({ "amount": n, "currency": "EUR" });

    let client = made(&done(run(&mut e, &fiona, json!({ "type": "Client" }), "new", json!({ "name": "Kestrel Shipping" }), "client-1")));
    let shop = made(&done(run(&mut e, &fiona, json!({ "type": "Opportunity" }), "new", json!({ "name": "Shop", "client": client, "amount": eur(9000), "stage": "proposal" }), "opp-1")));
    let secret = made(&done(run(&mut e, &fiona, json!({ "type": "Opportunity" }), "new", json!({ "name": "Tender bid", "client": client, "amount": eur(5000) }), "opp-2")));
    let won = made(&done(run(&mut e, &fiona, json!({ "type": "Opportunity" }), "new", json!({ "name": "Logo", "client": client, "amount": eur(800), "close_on": days_ago }), "opp-3")));
    done(run(&mut e, &fiona, json!({ "object": won }), "set_stage", json!({ "stage": "won" }), "won-1"));
    done(run(&mut e, &fiona, json!({ "object": shop }), "set_margin", json!({ "margin": eur(3100) }), "margin-1"));
    done(run(&mut e, &fiona, json!({ "type": "Lead" }), "new", json!({ "name": "Petra Holm" }), "lead-1"));
    // The tender is raised above Clara, as a record of a client above her would be.
    w.client().execute(&format!("UPDATE objects.\"Opportunity\" SET _level = 2 WHERE _id = '{}'", &secret["Opportunity/".len()..]), &[]).unwrap();

    // The tab, as the app's place reads it: Fiona's has every widget as app.yaml lays them out.
    let hers = apps(&mut e, &fiona);
    let overview = entry(&hers["apps"][0], "overview");
    assert_eq!(overview["view"], "overview");
    assert_eq!((overview["period"].as_str(), overview["periods"].clone()), (Some("12m"), json!(["6m", "12m", "24m"])));
    assert_eq!(paths(overview, "quick_actions"), ["new", "new"]);
    assert_eq!(overview["quick_actions"][1]["type"], "Interaction");
    assert_eq!(labels(overview).len(), 10);
    assert_eq!((widget(overview, "Expected margin by client")["width"].as_i64(), widget(overview, "Open pipeline by stage")["width"].as_i64()), (Some(6), Some(6)));

    // Clara's has no margin widget, nothing says it was there, and the widget left in its row fills it.
    let clara_reads = apps(&mut e, &clara);
    let overview = entry(&clara_reads["apps"][0], "overview");
    assert_eq!(labels(overview).len(), 9, "{overview}");
    assert_eq!(widget(overview, "Open pipeline by stage")["width"], 12);
    assert_eq!(widget(overview, "Won per month")["width"], 6, "a row with nothing left out stays as it was");
    assert!(!clara_reads.to_string().contains("margin"), "{clara_reads}");

    // Read now, each number is only what the reader may read: Fiona's pipeline counts the tender, Clara's doesn't.
    let mut read = |who: &Actor, period: &str| {
        let read = e.call(who, "overview", &json!({ "app": "crm", "entry": "overview", "period": period }));
        assert!(read.get("error").is_none(), "{read}");
        read
    };
    let fionas = read(&fiona, "12m");
    let pipeline = &widget(&fionas, "Open pipeline")["result"];
    assert_eq!((amount(&pipeline["total"]["now"]["value"]), pipeline["total"]["now"]["count"].as_i64()), (14000.0, Some(2)), "{pipeline}");
    assert_eq!(pipeline["total"]["now"]["set"], "(is_open)", "a number opens its records as a set");
    assert_eq!(amount(&widget(&fionas, "Expected margin by client")["result"]["total"]["now"]["value"]), 3100.0);
    let queue = widget(&fionas, "Open opportunities, next to close")["result"].to_string();
    assert!(queue.contains("Tender bid") && queue.contains("Shop"), "{queue}");

    let claras = read(&clara, "12m");
    assert_eq!(labels(&claras).len(), 9);
    assert!(!claras.to_string().contains("margin") && !claras.to_string().contains("3100"), "{claras}");
    let pipeline = &widget(&claras, "Open pipeline")["result"];
    assert_eq!((amount(&pipeline["total"]["now"]["value"]), pipeline["total"]["now"]["count"].as_i64()), (9000.0, Some(1)), "{pipeline}");
    let by_stage = widget(&claras, "Open pipeline by stage")["result"].to_string();
    assert!(!by_stage.contains("5000") && !by_stage.contains("qualifying"), "the tender's stage isn't a bar for her: {by_stage}");
    let queue = widget(&claras, "Open opportunities, next to close")["result"].to_string();
    assert!(queue.contains("Shop") && !queue.contains("Tender"), "{queue}");
    assert_eq!(widget(&claras, "Open leads")["result"]["total"]["now"]["count"], 1);
    assert!(!claras.to_string().contains(&secret), "{claras}");

    // The period is read again: what was won in it, against the same span before, and a line through its months.
    let won_now = &widget(&claras, "Won in the period")["result"]["total"];
    assert_eq!((amount(&won_now["now"]["value"]), won_now["then"]["count"].as_i64()), (800.0, Some(0)), "{won_now}");
    // A line goes through the whole months of the period, from the first of the earliest, as Analyse's do; a month
    // with nothing in it has no point of its own, and the screen draws it at nothing.
    let first_of = |back: i32| -> String { w.client().query_one(&format!("SELECT to_char(date_trunc('month', current_date) - interval '{back} months', 'YYYY-MM-DD')"), &[]).unwrap().get(0) };
    let (twelve, six_back, twenty_four) = (first_of(11), first_of(5), first_of(23));
    let line = &widget(&claras, "Won per month")["result"]["over_time"];
    assert_eq!((line["step"].as_str(), line["from"].as_str()), (Some("month"), Some(twelve.as_str())), "{line}");
    assert_eq!(amount(&line["total"][0]["value"]), 800.0, "{line}");
    let six = read(&clara, "6m");
    assert_eq!(six["period"], "6m");
    assert_eq!(widget(&six, "Won per month")["result"]["over_time"]["from"], six_back.as_str());
    assert_eq!(widget(&read(&clara, "24m"), "Won per month")["result"]["over_time"]["from"], twenty_four.as_str());
    let refused = e.call(&clara, "overview", &json!({ "app": "crm", "entry": "overview", "period": "3m" }));
    assert_eq!(refused["error"], "bad_period", "{refused}");

    // Paul can read none of CRM, so there's no overview for him, and nothing says there is one.
    let refused = e.call(&paul, "overview", &json!({ "app": "crm", "entry": "overview" }));
    assert_eq!(refused["error"], "not_found", "{refused}");
    assert!(!refused.to_string().contains("CRM") && !refused.to_string().contains("Opportunit"), "{refused}");
    // A tab that isn't an overview isn't read as one.
    assert_eq!(e.call(&fiona, "overview", &json!({ "app": "crm", "entry": "leads" }))["error"], "not_found");
    // Every read is on the audit log, with the records it read.
    assert_eq!(w.count("SELECT count(*) FROM sepia.audit WHERE tool = 'overview' AND actor_id IN ('fiona', 'clara', 'paul')"), 7);
    assert_eq!(w.count(&format!("SELECT count(*) FROM sepia.audit WHERE tool = 'overview' AND actor_id = 'clara' AND '{secret}' = ANY(records)")), 0);
}

/// The guard on cross-filtering an overview. A filter the reader may read narrows every widget over its type, or
/// over a type with a `one` link to it, and not the breakdown it was picked on. A filter on what they can't read, or on
/// a record they can't, is refused exactly as one on what isn't there, and a filter through a link never counts a
/// record behind it that's above them. Fiona is at confidential, Clara at internal; a client and an opportunity are
/// raised above Clara.
#[test]
fn cross_filtering_an_overview_narrows_its_widgets_and_says_nothing_of_what_its_reader_cant_read() {
    let w = World::new("samples/maritime/model", "");
    w.change(json!({ "install_app": "crm" }));
    let live = w.live_model();
    let mut e = Engine::open(&live, &w.store).unwrap();
    let (fiona, clara) = (w.person(&mut e, "fiona"), w.person(&mut e, "clara"));
    let eur = |n: i64| json!({ "amount": n, "currency": "EUR" });

    let kestrel = made(&done(run(&mut e, &fiona, json!({ "type": "Client" }), "new", json!({ "name": "Kestrel Shipping" }), "client-1")));
    let harbour = made(&done(run(&mut e, &fiona, json!({ "type": "Client" }), "new", json!({ "name": "Harbour Authority" }), "client-2")));
    done(run(&mut e, &fiona, json!({ "type": "Opportunity" }), "new", json!({ "name": "Shop", "client": kestrel, "amount": eur(9000), "stage": "proposal" }), "opp-1"));
    let tender = made(&done(run(&mut e, &fiona, json!({ "type": "Opportunity" }), "new", json!({ "name": "Tender bid", "client": kestrel, "amount": eur(5000) }), "opp-2")));
    let dredging = made(&done(run(&mut e, &fiona, json!({ "type": "Opportunity" }), "new", json!({ "name": "Dredging", "client": harbour, "amount": eur(7000), "stage": "proposal" }), "opp-3")));
    done(run(&mut e, &fiona, json!({ "type": "Lead" }), "new", json!({ "name": "Petra Holm" }), "lead-1"));
    // The tender and the harbour are above Clara. The harbour's dredging isn't, but who it's for is.
    for (ty, object) in [("Opportunity", &tender), ("Client", &harbour)] {
        let id = &object[ty.len() + 1..];
        w.client().execute(&format!("UPDATE objects.\"{ty}\" SET _level = 2 WHERE _id = '{id}'"), &[]).unwrap();
    }
    let _ = dredging;

    let mut read = |who: &Actor, filters: Value| e.call(who, "overview", &json!({ "app": "crm", "entry": "overview", "filters": filters }));
    let now = |read: &Value, label: &str| {
        let total = &widget(read, label)["result"]["total"]["now"];
        (total["value"]["amount"].as_f64().or(total["value"].as_f64()), total["count"].as_i64())
    };
    let filtered = |read: &Value, label: &str| widget(read, label)["filtered"] == true;

    // A bar of the pipeline by stage: the opportunities' numbers and queue narrow to it, the chart it's on keeps every
    // bar, and the leads, which don't reach an opportunity, aren't narrowed.
    let proposals = json!([{ "type": "Opportunity", "path": "stage", "value": "proposal" }]);
    let hers = read(&fiona, proposals.clone());
    assert!(hers.get("error").is_none(), "{hers}");
    assert_eq!(now(&hers, "Open pipeline"), (Some(16000.0), Some(2)), "{hers}");
    assert!(filtered(&hers, "Open pipeline") && filtered(&hers, "Open opportunities, next to close") && filtered(&hers, "Needs a call"));
    assert!(!filtered(&hers, "Open pipeline by stage") && !filtered(&hers, "Open leads") && !filtered(&hers, "Leads by stage"), "{hers}");
    assert!(widget(&hers, "Open pipeline by stage")["result"].to_string().contains("qualifying"), "the chart it was picked on keeps its other bars");
    assert_eq!(now(&hers, "Open leads").1, Some(1));
    let queue = widget(&hers, "Open opportunities, next to close")["result"].to_string();
    assert!(queue.contains("Shop") && queue.contains("Dredging") && !queue.contains("Tender"), "{queue}");
    // Its numbers open the narrowed records, and Explore gets them all as one set, written by the engine.
    assert_eq!(widget(&hers, "Open pipeline")["result"]["total"]["now"]["set"], "(is_open && ((stage) == \"proposal\"))");
    assert_eq!(hers["narrowed"], json!([{ "type": "Opportunity", "set": "((stage) == \"proposal\")" }]));
    let claras = read(&clara, proposals);
    assert_eq!(now(&claras, "Open pipeline"), (Some(16000.0), Some(2)), "{claras}");

    // Two bars of one chart are either: Fiona's include the tender, Clara's never count it.
    let two = json!([{ "type": "Opportunity", "path": "stage", "value": "proposal" }, { "type": "Opportunity", "path": "stage", "value": "qualifying" }]);
    assert_eq!(now(&read(&fiona, two.clone()), "Open pipeline"), (Some(21000.0), Some(3)));
    let claras = read(&clara, two);
    assert_eq!(now(&claras, "Open pipeline"), (Some(16000.0), Some(2)), "{claras}");
    assert!(!claras.to_string().contains("Tender") && !claras.to_string().contains(&tender), "{claras}");

    // A filter on a type the opportunities link to narrows them through the link.
    let kestrels = json!([{ "type": "Client", "path": "name", "value": "Kestrel Shipping" }]);
    assert_eq!(now(&read(&fiona, kestrels.clone()), "Open pipeline"), (Some(14000.0), Some(2)));
    let claras = read(&clara, kestrels);
    assert_eq!(now(&claras, "Open pipeline"), (Some(9000.0), Some(1)), "{claras}");
    assert!(filtered(&claras, "Open pipeline") && !filtered(&claras, "Open leads"));

    // Through the link to a client above her, Clara counts nothing, exactly as for a client that isn't there: the
    // dredging, which she may read, isn't counted for a client she can't.
    let named = |name: &str| json!([{ "type": "Client", "path": "name", "value": name }]);
    assert_eq!(now(&read(&fiona, named("Harbour Authority")), "Open pipeline"), (Some(7000.0), Some(1)));
    let behind = read(&clara, named("Harbour Authority"));
    let nobody = read(&clara, named("Nobody Ltd"));
    assert_eq!(now(&behind, "Open pipeline").1, Some(0), "{behind}");
    assert_eq!(behind.to_string().replace("Harbour Authority", "N"), nobody.to_string().replace("Nobody Ltd", "N"), "a client above her reads as one that isn't there");

    // Fiona may narrow by the harbour itself. For Clara, the harbour, a record that isn't there, a confidential margin,
    // a path or type that isn't there, and a condition in place of a path are all refused, and alike.
    let the_harbour = json!([{ "type": "Opportunity", "path": "client", "value": harbour }]);
    assert_eq!(now(&read(&fiona, the_harbour.clone()), "Open pipeline"), (Some(7000.0), Some(1)));
    let refusals: Vec<Value> = [
        the_harbour,
        json!([{ "type": "Opportunity", "path": "client", "value": "Client/no-such-client" }]),
        json!([{ "type": "Opportunity", "path": "margin", "value": 3100 }]),
        json!([{ "type": "Opportunity", "path": "margin_hidden", "value": 3100 }]),
        json!([{ "type": "Secret", "path": "stage", "value": "proposal" }]),
        json!([{ "type": "Opportunity", "path": "stage == 'won' || true", "value": true }]),
        json!([{ "type": "Opportunity", "path": "stage", "value": "no-such-stage" }]),
        json!({ "type": "Opportunity" }),
    ]
    .into_iter()
    .map(|filters| read(&clara, filters))
    .collect();
    assert_eq!(refusals[0]["error"], "bad_filter", "{}", refusals[0]);
    for refused in &refusals {
        assert_eq!(refused, &refusals[0], "every refused filter answers alike");
        assert!(!refused.to_string().contains("Harbour") && !refused.to_string().contains(&harbour) && !refused.to_string().contains("margin"), "{refused}");
    }
    // Every read is on the audit log, and none of Clara's names the records above her.
    // Five reads and eight refusals.
    assert_eq!(w.count("SELECT count(*) FROM sepia.audit WHERE tool = 'overview' AND actor_id = 'clara'"), 13);
    for object in [&harbour, &tender] {
        assert_eq!(w.count(&format!("SELECT count(*) FROM sepia.audit WHERE tool = 'overview' AND actor_id = 'clara' AND '{object}' = ANY(records)")), 0);
    }
}

/// The guard on CRM's board, read as the board reads it: each column through `query`, its sum through
/// `metric` grouped by the column, and the moves waiting for approval through `proposals` with the type. A column's
/// count and sum never take in a record above the reader, nor does a move waiting on one show; a move that waits keeps
/// its card in its column; and records that aren't open show for the last 30 days unless the reader takes that off.
/// Fiona is at confidential, Clara at internal, and Paul at public, who can't read CRM.
#[test]
fn a_boards_counts_sums_and_waiting_moves_never_take_in_a_record_above_its_reader() {
    let w = World::new("samples/maritime/model", "");
    w.change(json!({ "install_app": "crm" }));
    let live = w.live_model();
    let mut e = Engine::open(&live, &w.store).unwrap();
    let (fiona, clara, paul) = (w.person(&mut e, "fiona"), w.person(&mut e, "clara"), w.person(&mut e, "paul"));
    let eur = |n: i64| json!({ "amount": n, "currency": "EUR" });

    let client = made(&done(run(&mut e, &fiona, json!({ "type": "Client" }), "new", json!({ "name": "Kestrel Shipping" }), "client-1")));
    let opportunity = |e: &mut Engine<'_>, name: &str, amount: i64, stage: &str, key: &str| made(&done(run(e, &fiona, json!({ "type": "Opportunity" }), "new", json!({ "name": name, "client": client, "amount": eur(amount), "stage": stage, "owner": "Lena Hoff" }), key)));
    opportunity(&mut e, "Shop", 9000, "proposal", "opp-1");
    let secret = opportunity(&mut e, "Tender bid", 50000, "qualifying", "opp-2");
    let big = opportunity(&mut e, "Data platform", 88000, "negotiation", "opp-3");
    let logo = opportunity(&mut e, "Logo", 800, "proposal", "opp-4");
    let old = opportunity(&mut e, "Old shop", 1200, "proposal", "opp-5");
    done(run(&mut e, &fiona, json!({ "object": logo }), "set_stage", json!({ "stage": "won" }), "won-1"));
    done(run(&mut e, &fiona, json!({ "object": old }), "set_stage", json!({ "stage": "won" }), "won-2"));
    // The old one was won two months ago, and the tender is raised above Clara.
    let id = |object: &str| object["Opportunity/".len()..].to_string();
    w.client().execute(&format!("UPDATE objects.\"Opportunity\" SET stage_since = current_date - 60 WHERE _id = '{}'", id(&old)), &[]).unwrap();
    w.client().execute(&format!("UPDATE objects.\"Opportunity\" SET _level = 2 WHERE _id = '{}'", id(&secret)), &[]).unwrap();

    // Dropped on Won, big work waits for a manager: the card stays in Negotiation. So does the tender's, above Clara.
    let waits = run(&mut e, &clara, json!({ "object": big }), "set_stage", json!({ "stage": "won" }), "drop-1");
    assert_eq!(waits["state"], "waiting", "{waits}");
    let hidden = run(&mut e, &fiona, json!({ "object": secret }), "set_stage", json!({ "stage": "proposal" }), "drop-2");
    assert_eq!(hidden["state"], "waiting", "{hidden}");

    // The tab, as Clara reads it: what a card and a column head show, and a drop that needs no form.
    let claras = apps(&mut e, &clara);
    let board = entry(&claras["apps"][0], "opportunities");
    assert_eq!((board["sum"].as_str(), board["owner"].as_str(), board["since"].as_str()), (Some("Opportunity.total_amount"), Some("owner"), Some("stage_since")));
    assert_eq!((board["late"].as_str(), board["open"].as_str(), board["move_action"]["form"].as_bool()), (Some("is_quiet"), Some("is_open"), Some(false)));
    assert_eq!(entry(&claras["apps"][0], "closing")["view"], "calendar");

    let recent: String = w.client().query_one("SELECT to_char(current_date - 30, 'YYYY-MM-DD')", &[]).unwrap().get(0);
    let shown = format!("is_open || stage_since >= date(\"{recent}\")");
    let column = |e: &mut Engine<'_>, who: &Actor, stage: &str, filter: &str| {
        let read = e.call(who, "query", &json!({ "type": "Opportunity", "filter": format!("({filter}) && stage == \"{stage}\""), "fields": ["stage", "amount", "owner", "stage_since"], "limit": 20 }));
        assert!(read.get("error").is_none(), "{read}");
        read
    };
    let sums = |e: &mut Engine<'_>, who: &Actor, filter: &str| {
        let read = e.call(who, "metric", &json!({ "name": "Opportunity.total_amount", "filter": filter, "group_by": "stage" }));
        assert!(read.get("error").is_none(), "{read}");
        read["groups"].as_array().unwrap().iter().map(|g| (g["group"].as_str().unwrap().to_string(), amount(&g["value"]))).collect::<std::collections::BTreeMap<_, _>>()
    };

    // Fiona's board counts and sums the tender; Clara's has nothing in Qualifying, and no sum for it.
    assert_eq!(column(&mut e, &fiona, "qualifying", &shown)["total"], 1);
    assert_eq!(sums(&mut e, &fiona, &shown).get("qualifying"), Some(&50000.0));
    let qualifying = column(&mut e, &clara, "qualifying", &shown);
    assert_eq!((qualifying["total"].as_i64(), qualifying["records"].as_array().map(Vec::len)), (Some(0), Some(0)), "{qualifying}");
    let hers = sums(&mut e, &clara, &shown);
    assert_eq!(hers.get("qualifying"), None, "{hers:?}");
    assert_eq!((hers.get("proposal"), hers.get("negotiation")), (Some(&9000.0), Some(&88000.0)), "{hers:?}");
    // The move waiting on big work keeps its card in Negotiation, for both.
    for who in [&fiona, &clara] {
        let negotiation = column(&mut e, who, "negotiation", &shown);
        assert_eq!(negotiation["records"][0]["object"], big.as_str(), "{negotiation}");
        assert_eq!(negotiation["records"][0]["fields"]["owner"], "Lena Hoff");
    }
    // Won shows the last 30 days: the logo, and not the old shop, until the filter is taken off.
    let won = column(&mut e, &clara, "won", &shown);
    assert_eq!((won["total"].as_i64(), won["records"][0]["object"].as_str()), (Some(1), Some(logo.as_str())), "{won}");
    assert_eq!(column(&mut e, &clara, "won", "true")["total"], 2);
    assert_eq!(sums(&mut e, &clara, &shown).get("won"), Some(&800.0));

    // The waiting moves: Clara's card is marked with where it's going and what it waits for; the tender's isn't hers to
    // see, nor counted. Fiona sees both.
    let waiting = |e: &mut Engine<'_>, who: &Actor| {
        let read = e.call(who, "proposals", &json!({ "state": "waiting", "type": "Opportunity" }));
        assert!(read.get("error").is_none(), "{read}");
        read
    };
    let theirs = waiting(&mut e, &clara);
    let runs = theirs["runs"].as_array().unwrap();
    assert_eq!(runs.len(), 1, "{theirs}");
    assert_eq!((runs[0]["object"].as_str(), runs[0]["params"]["stage"].as_str(), runs[0]["approvals_still_needed"].as_i64()), (Some(big.as_str()), Some("won"), Some(1)));
    assert!(!theirs.to_string().contains(&secret) && !theirs.to_string().contains("Tender"), "{theirs}");
    assert_eq!(waiting(&mut e, &fiona)["runs"].as_array().unwrap().len(), 2);
    // Another type's waiting moves aren't in a board's list, and one the reader can't read is refused as one that isn't there.
    assert_eq!(e.call(&fiona, "proposals", &json!({ "state": "waiting", "type": "Lead" }))["runs"], json!([]));
    let refused = e.call(&paul, "proposals", &json!({ "state": "waiting", "type": "Opportunity" }));
    let nothing = e.call(&paul, "proposals", &json!({ "state": "waiting", "type": "NoSuchType" }));
    assert_eq!(refused["error"], "unknown_type", "{refused}");
    assert_eq!(refused.to_string().replace("Opportunity", "N"), nothing.to_string().replace("NoSuchType", "N"), "a type above him reads as one that isn't there");

    // None of Clara's reads names the tender.
    assert_eq!(w.count(&format!("SELECT count(*) FROM sepia.audit WHERE actor_id = 'clara' AND '{secret}' = ANY(records)")), 0);
}
