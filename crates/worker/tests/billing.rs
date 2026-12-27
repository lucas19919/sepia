//! Billing and outgoing webhooks, on two samples, maritime and crm.
//!
//! **Subscriptions** (`samples/apps/subscriptions`) is installed after CRM and synced from a local server shaped like
//! Stripe's API: its customers, their subscriptions with what each brings in a month and when it renews, canceled ones
//! too, and their invoices. A billing customer links to CRM's client whose address is the same, through a link matched
//! `on` a property of a type Sepia owns. On crm, CRM's Client took the firm's Customer over, so the link follows it.
//!
//! The guard: a billing customer is as secret as its client, and its subscriptions and invoices as secret as it, so a
//! reader below a confidential client's level never has them listed, counted or opened, and the monthly amounts are
//! only read and counted by someone cleared for them.
//!
//! **Web delivery** (`samples/apps/web_delivery`) puts a website's version live through `delivery`, an outside service
//! reached by the `webhook` connector, here a local fake. Nothing leaves before a person approves it and the rights are
//! confirmed, a retry after a dropped connection sends the same idempotency key and the service does it once, the token
//! is never on the record, and an address inside the firm is never called.
//!
//! Needs the containers from `docker compose up` in `deploy/`.

use crate::apps::{CRM_CUSTOMERS, World, done, made, run};
use crate::mail::{http, repo, run_worker};
use sepia_engine::{Actor, Engine, actors};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};

fn python() -> String {
    std::env::var("SEPIA_PYTHON").unwrap_or_else(|_| "python".to_string())
}

/// A fake from tests/fakes, started for one test, with the first line it prints. It stops when the test ends.
pub(crate) struct Fake {
    child: Child,
    pub(crate) said: Value,
}

impl Fake {
    pub(crate) fn start(script: &str, args: &[&str]) -> Self {
        let python = python();
        let parts: Vec<&str> = python.split_whitespace().collect();
        let (program, prefix) = parts.split_first().unwrap();
        let mut child = Command::new(program).args(prefix).arg(repo().join("tests/fakes").join(script)).args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().expect("python runs");
        let mut line = String::new();
        BufReader::new(child.stdout.take().unwrap()).read_line(&mut line).unwrap();
        let said = serde_json::from_str(&line).unwrap_or_else(|_| panic!("{script} didn't start: {line}"));
        Self { child, said }
    }

    pub(crate) fn port(&self, name: &str) -> u64 {
        self.said[name].as_u64().unwrap()
    }
}

impl Drop for Fake {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub(crate) fn get(port: u64, path: &str) -> Vec<Value> {
    serde_json::from_str::<Value>(&http(port, "GET", path, "")).unwrap().as_array().unwrap().clone()
}

/// Ines reads at internal in every compartment the model has, so only her level keeps a record from her: on crm,
/// customers are sales', and someone outside sales wouldn't see billing at all.
fn internal(w: &World, e: &mut Engine<'_>) -> Actor {
    let live = w.live_model();
    let token = actors::add(&mut w.client(), &live.ontology, "ines", "person", "internal", &live.ontology.compartments, None).unwrap();
    e.authenticate(&token).unwrap()
}

fn total(read: &Value) -> i64 {
    read["total"].as_i64().unwrap_or_else(|| panic!("{read}"))
}

pub(crate) fn price(amount: i64, interval: &str) -> Value {
    json!({ "unit_amount": amount, "product": "prod_care", "nickname": "Care", "recurring": { "interval": interval, "interval_count": 1 } })
}

/// The sample, what CRM's install joins there, the type CRM's client is installed as and the name a link to it takes,
/// and what the store starts with.
struct Sample {
    model: &'static str,
    crm_joins: Value,
    client_type: &'static str,
    client_link: &'static str,
    seed: String,
}

fn maritime() -> Sample {
    Sample { model: "samples/maritime/model", crm_joins: json!({}), client_type: "Client", client_link: "client", seed: String::new() }
}

/// CRM-from-Salesforce, with CRM taking over its customers. The state office is in government, which the sample raises
/// to confidential, so a sync keeps it there.
fn crm() -> Sample {
    let government = "INSERT INTO objects.\"Customer\" (_id, _source, _first_sync, _last_change, name, email, country, industry, sales_id, _level) VALUES
      ('crm:001G', 'crm', 1, 1, 'State Office', 'desk@state.example', 'US', 'Government', '001G', 2);";
    Sample { model: "samples/crm", crm_joins: json!({ "Client": { "take_over": "Customer" }, "Opportunity": { "as": "Deal" } }), client_type: "Customer", client_link: "customer", seed: format!("{CRM_CUSTOMERS}{government}") }
}

/// The client a record links to, by its link to CRM's client type, as the store holds it.
fn linked_client(w: &World, from_type: &str, link: &str, billing_id: &str) -> Option<String> {
    w.client()
        .query_opt(
            &format!("SELECT l.to_id FROM sepia.links l JOIN objects.\"{from_type}\" b ON b._id = l.from_id WHERE l.from_type = $1 AND l.link = $2 AND b.billing_id = $3"),
            &[&from_type, &link, &billing_id],
        )
        .unwrap()
        .map(|r| r.get(0))
}

fn billing_on(sample: Sample) {
    let stripe = Fake::start("apis.py", &[]);
    let port = stripe.port("stripe");
    let put = json!({
        "customers": [
            { "id": "cus_open", "name": "Acme Billing", "email": " AP@Acme.example " },
            { "id": "cus_secret", "name": "State Billing", "email": "desk@state.example" },
            { "id": "cus_stray", "name": "Nobody We Know", "email": "x@nowhere.example" },
        ],
        "subscriptions": [
            { "id": "sub_open", "customer": "cus_open", "status": "active", "currency": "eur", "current_period_end": 1798761600,
              "items": { "data": [{ "quantity": 2, "price": price(4900, "month") }] } },
            { "id": "sub_secret", "customer": "cus_secret", "status": "past_due", "currency": "eur",
              "items": { "data": [{ "quantity": 1, "price": price(120000, "year") }] } },
            { "id": "sub_gone", "customer": "cus_stray", "status": "canceled", "currency": "eur", "canceled_at": 1767225600,
              "items": { "data": [{ "quantity": 1, "price": price(1000, "month") }] } },
        ],
        "invoices": [
            { "id": "in_open", "customer": "cus_open", "subscription": "sub_open", "number": "B-1", "status": "paid", "currency": "eur", "total": 9800 },
            { "id": "in_secret", "customer": "cus_secret", "subscription": "sub_secret", "number": "B-2", "status": "open", "currency": "eur", "total": 120000, "amount_due": 120000, "due_date": 1767225600 },
        ],
    });
    http(port, "POST", "/_put", &put.to_string());

    let w = World::new(sample.model, &sample.seed);
    w.change(json!({ "install_app": "crm", "joins": sample.crm_joins }));
    let (read, published) = w.change(json!({ "install_app": "subscriptions", "joins": {} }));
    assert_eq!(read["title"], "Install Subscriptions", "{read}");
    assert!(published.get("error").is_none(), "{published}");
    let live = w.live_model();
    assert_eq!(live.ontology.object_types["BillingCustomer"].links[sample.client_link].to, sample.client_type, "the link follows CRM's client");
    assert_eq!(live.bindings.as_ref().unwrap().sources["billing"].connector, "stripe");

    // CRM's clients, as people keep them: Acme at internal, and the state's confidential.
    let mut e = Engine::open(&live, &w.store).unwrap();
    let fiona = w.person(&mut e, "fiona");
    if sample.client_type == "Client" {
        made(&done(run(&mut e, &fiona, json!({ "type": "Client" }), "new", json!({ "name": "Acme", "email": "ap@acme.example" }), "client-1")));
        made(&done(run(&mut e, &fiona, json!({ "type": "Client" }), "new", json!({ "name": "State Office", "email": "desk@state.example" }), "client-2")));
        w.client().execute("UPDATE objects.\"Client\" SET _level = 2 WHERE name = 'State Office'", &[]).unwrap();
    }

    let raw = std::env::temp_dir().join(format!("billing-{}-raw", sample.client_type));
    let billing = format!("http://127.0.0.1:{port}?key=sk_test_fake");
    run_worker("sync", &w.live, &w.store, &["--raw", &raw.to_string_lossy(), "--only", "billing"], &[("SEPIA_SOURCE_BILLING_DSN", &billing), ("SEPIA_ALLOW_LOCAL_SERVICES", "1")]);
    let _ = std::fs::remove_dir_all(&raw);

    // Everything Stripe holds is read, canceled subscriptions too, with what each brings in a month.
    let live = w.live_model();
    let mut e = Engine::open(&live, &w.store).unwrap();
    let (fiona, ines) = (w.person(&mut e, "fiona"), internal(&w, &mut e));
    assert_eq!(total(&e.call(&fiona, "query", &json!({ "type": "BillingCustomer" }))), 3);
    assert_eq!(total(&e.call(&fiona, "query", &json!({ "type": "Subscription" }))), 3);
    let open = e.call(&fiona, "query", &json!({ "type": "Subscription", "filter": "billing_id == 'sub_open'", "fields": ["mrr", "status", "renews_on", "plan", "interval"] }));
    let fields = &open["records"][0]["fields"];
    assert_eq!(fields["mrr"]["amount"].as_f64(), Some(98.0), "{open}");
    assert_eq!((fields["status"].as_str(), fields["plan"].as_str(), fields["interval"].as_str()), (Some("active"), Some("Care"), Some("month")), "{open}");
    assert!(fields["renews_on"].as_str().is_some_and(|d| d.starts_with("2027-")), "{open}");
    assert_eq!(total(&e.call(&fiona, "query", &json!({ "type": "Subscription", "filter": "is_live" }))), 2, "the canceled one isn't live");

    // Each billing customer is linked to the client with its address, in any case; one no client has stays unlinked.
    let acme = linked_client(&w, "BillingCustomer", sample.client_link, "cus_open").expect("Acme's billing customer isn't linked to its client");
    let acme_name: String = w.client().query_one(&format!("SELECT name FROM objects.\"{}\" WHERE _id = $1", sample.client_type), &[&acme]).unwrap().get(0);
    assert!(acme_name.starts_with("Acme"), "{acme_name}");
    assert!(linked_client(&w, "BillingCustomer", sample.client_link, "cus_secret").is_some());
    assert_eq!(linked_client(&w, "BillingCustomer", sample.client_link, "cus_stray"), None);
    let with_billing = e.call(&fiona, "query", &json!({ "type": sample.client_type, "filter": "count(billing_customers) > 0" }));
    assert_eq!(total(&with_billing), 2, "{with_billing}");

    // The guard. The state's billing customer, subscription and invoice are as secret as the state: Ines, at internal,
    // never has them listed, counted or opened, and doesn't see or count what any subscription brings in.
    for (ty, id) in [("BillingCustomer", "cus_secret"), ("Subscription", "sub_secret"), ("BillingInvoice", "in_secret")] {
        assert_eq!(w.count(&format!("SELECT _level::bigint FROM objects.\"{ty}\" WHERE billing_id = '{id}'")), 2, "{ty} {id} isn't as secret as its client");
    }
    assert_eq!(total(&e.call(&ines, "query", &json!({ "type": "BillingCustomer" }))), 2);
    let subs = e.call(&ines, "query", &json!({ "type": "Subscription", "fields": ["plan", "status", "mrr"] }));
    assert_eq!(total(&subs), 2, "{subs}");
    let said = subs.to_string();
    assert!(!said.contains("past_due") && !said.contains("1200"), "{subs}");
    assert!(subs["records"].as_array().unwrap().iter().all(|r| r["fields"]["mrr"] == json!({ "withheld": true })), "{subs}");
    let narrowed = e.call(&ines, "query", &json!({ "type": "Subscription", "filter": "mrr != null" }));
    assert!(narrowed.get("error").is_some(), "Ines narrowed subscriptions by an amount she can't read: {narrowed}");
    assert_eq!(total(&e.call(&ines, "query", &json!({ "type": "BillingInvoice" }))), 1);
    let secret = "BillingInvoice/billing:in_secret";
    for tool in ["open", "read"] {
        let refused = e.call(&ines, tool, &json!({ "object": secret }));
        assert_eq!(refused["error"], "not_found", "{tool}: {refused}");
        assert!(!refused.to_string().contains("B-2"), "{refused}");
    }
    let signals = e.call(&ines, "flags", &json!({}));
    assert!(!signals.to_string().contains("sub_secret") && !signals.to_string().contains("in_secret"), "{signals}");
    // Fiona reads it all: the state's failing payment is a signal for her.
    assert_eq!(total(&e.call(&fiona, "query", &json!({ "type": "BillingInvoice" }))), 2);
    let hers = e.call(&fiona, "flags", &json!({}));
    assert!(hers.to_string().contains("payment_failing"), "{hers}");
}

#[test]
fn on_maritime_billing_syncs_from_stripe_links_to_clients_by_address_and_hides_what_a_reader_isnt_cleared_for() {
    billing_on(maritime());
}

#[test]
fn on_crm_billing_links_to_the_customer_crm_took_over_and_hides_what_a_reader_isnt_cleared_for() {
    billing_on(crm());
}

/// The web delivery story, on one sample: a version goes live only through an approval and the outbox.
fn going_live_on(sample: Sample) {
    let service = Fake::start("webhook.py", &[]);
    let port = service.port("port");
    let token = service.said["token"].as_str().unwrap().to_string();
    let w = World::new(sample.model, &sample.seed);
    w.change(json!({ "install_app": "crm", "joins": sample.crm_joins }));
    let (read, _) = w.change(json!({ "install_app": "web_delivery", "joins": {} }));
    assert_eq!(read["title"], "Install Web delivery", "{read}");
    let live = w.live_model();
    assert_eq!(live.profiles["delivery"].connector, "webhook");
    let mut e = Engine::open(&live, &w.store).unwrap();
    let (fiona, ines) = (w.person(&mut e, "fiona"), internal(&w, &mut e));

    let client = if sample.client_type == "Client" {
        made(&done(run(&mut e, &fiona, json!({ "type": "Client" }), "new", json!({ "name": "Kessler Bau" }), "client-1")))
    } else {
        "Customer/crm:001A".to_string()
    };
    let mut params = json!({ "name": "Kessler Bau", "address": "kessler-bau.example" });
    params[sample.client_link] = json!(client);
    let site = made(&done(run(&mut e, &ines, json!({ "type": "Website" }), "new", params, "site-1")));
    let version = made(&done(run(
        &mut e,
        &ines,
        json!({ "type": "PreviewVersion" }),
        "new",
        json!({ "website": site, "label": "New home page", "preview_id": "pv_1", "tree_hash": "3f9a1c", "share_link": "https://preview.example/pv_1" }),
        "version-1",
    )));
    done(run(&mut e, &ines, json!({ "object": version }), "opened", json!({}), "opened-1"));

    // It can't go live before the client approves it, nor without the rights confirmed.
    let early = run(&mut e, &ines, json!({ "object": version }), "promote_live", json!({ "rights_confirmed": true }), "early");
    assert_eq!(early["error"], "not_allowed", "{early}");
    done(run(&mut e, &ines, json!({ "object": version }), "approve", json!({}), "approve-1"));
    let unconfirmed = run(&mut e, &ines, json!({ "object": version }), "promote_live", json!({ "rights_confirmed": false }), "unconfirmed");
    assert_eq!(unconfirmed["error"], "not_allowed", "{unconfirmed}");

    // With the rights confirmed, it waits for a person, and nothing has left.
    let env = [("SEPIA_SOURCE_DELIVERY_DSN", format!("http://127.0.0.1:{port}?auth=bearer&token={token}")), ("SEPIA_ALLOW_LOCAL_SERVICES", "1".to_string())];
    let env: Vec<(&str, &str)> = env.iter().map(|(k, v)| (*k, v.as_str())).collect();
    let outbox = |w: &World| run_worker("outbox", &w.live, &w.store, &["--once"], &env)["outbox"].clone();
    let proposed = run(&mut e, &ines, json!({ "object": version }), "promote_live", json!({ "rights_confirmed": true }), "go-live");
    assert_eq!(proposed["state"], "waiting", "{proposed}");
    let id = proposed["run"].as_i64().unwrap();
    assert_eq!(outbox(&w)["sent"], json!([]));
    assert!(get(port, "/_seen").is_empty(), "something left before it was approved");
    assert!(e.call(&ines, "decide", &json!({ "id": id, "decision": "approve" })).get("error").is_some(), "Ines approved her own");
    let approved = e.call(&fiona, "decide", &json!({ "id": id, "decision": "approve" }));
    assert_eq!(approved["state"], "pending", "{approved}");

    // The connection drops after the service did it. The outbox tries again with the same key, and it's done once.
    http(port, "POST", "/_fail", &json!({ "mode": "drop_after", "times": 1 }).to_string());
    let first = outbox(&w);
    assert_eq!(first["sent"][0]["state"], "pending", "an idempotent call is tried again: {first}");
    w.client().batch_execute("UPDATE sepia.outbox SET next_attempt = now() WHERE finished_at IS NULL").unwrap();
    let second = outbox(&w);
    assert_eq!(second["sent"][0]["state"], "done", "{second}");
    let seen = get(port, "/_seen");
    assert_eq!(seen.len(), 2, "{seen:?}");
    assert_eq!(seen[0]["key"], seen[1]["key"], "the retry sent another key: {seen:?}");
    assert!(seen[0]["key"].as_str().unwrap().starts_with("sepia-"));
    assert_eq!(seen[0]["path"], "/previews/pv_1/promote");
    assert_eq!(seen[0]["body"], json!({ "address": "kessler-bau.example", "rights_confirmed": true, "tree_hash": "3f9a1c" }));
    assert_eq!(get(port, "/_applied").len(), 1, "the service put it live twice");
    assert_eq!(outbox(&w)["sent"], json!([]));

    // The version is live, with where the service says, and it can't go live again.
    let opened = e.call(&ines, "open", &json!({ "object": version }));
    assert_eq!(opened["properties"]["state"], "live", "{opened}");
    assert_eq!(opened["properties"]["live_url"], "https://live.example/previews/pv_1/promote");
    assert!(opened["properties"]["live_at"].is_string(), "{opened}");
    assert!(!opened.to_string().contains("secret_note"), "only what the profile declares is kept: {opened}");
    let again = run(&mut e, &ines, json!({ "object": version }), "promote_live", json!({ "rights_confirmed": true }), "again");
    assert_eq!(again["error"], "not_allowed", "{again}");
    // Every call is on the record, and the token never is.
    assert!(w.count("SELECT count(*) FROM sepia.audit WHERE tool = 'outbox'") >= 2);
    assert_eq!(w.count(&format!("SELECT count(*) FROM sepia.audit WHERE args::text LIKE '%{token}%' OR outcome LIKE '%{token}%'")), 0);
    assert_eq!(w.count(&format!("SELECT count(*) FROM sepia.runs WHERE coalesce(result::text, '') LIKE '%{token}%'")), 0);

    // A login pointing inside the firm is never called: the call is turned down, and nothing reaches the service.
    let second = made(&done(run(&mut e, &ines, json!({ "type": "PreviewVersion" }), "new", json!({ "website": site, "label": "Fix", "preview_id": "pv_2", "tree_hash": "77aa" }), "version-2")));
    done(run(&mut e, &ines, json!({ "object": second }), "approve", json!({}), "approve-2"));
    let proposed = run(&mut e, &ines, json!({ "object": second }), "promote_live", json!({ "rights_confirmed": true }), "go-live-2");
    let id = proposed["run"].as_i64().unwrap();
    assert_eq!(e.call(&fiona, "decide", &json!({ "id": id, "decision": "approve" }))["state"], "pending");
    let inside = [("SEPIA_SOURCE_DELIVERY_DSN", format!("https://10.0.0.5/hooks?auth=bearer&token={token}"))];
    let inside: Vec<(&str, &str)> = inside.iter().map(|(k, v)| (*k, v.as_str())).collect();
    let mut worker = Command::new(env!("CARGO_BIN_EXE_sepia-worker"));
    worker.env_remove("SEPIA_ALLOW_LOCAL_SERVICES");
    for (k, v) in &inside {
        worker.env(k, v);
    }
    let output = worker.current_dir(repo()).arg("outbox").arg(&w.live).args(["--once", "--store", &w.store, "--python", &python()]).output().unwrap();
    let verdict: Value = serde_json::from_str(String::from_utf8_lossy(&output.stdout).lines().last().unwrap_or_default()).unwrap();
    assert_eq!(verdict["outbox"]["sent"][0]["state"], "rejected", "{verdict}");
    let ended = e.call(&ines, "proposal", &json!({ "id": id }));
    assert!(ended.to_string().contains("private network"), "{ended}");
    assert!(!ended.to_string().contains(&token) && !ended.to_string().contains("10.0.0.5"), "{ended}");
    assert_eq!(get(port, "/_seen").len(), 2, "nothing more reached the service");
}

#[test]
fn on_maritime_a_version_goes_live_only_through_an_approval_and_the_outbox_once_and_never_inside_the_firm() {
    going_live_on(maritime());
}

#[test]
fn on_crm_a_version_goes_live_only_through_an_approval_and_the_outbox_once_and_never_inside_the_firm() {
    going_live_on(crm());
}
