//! Batches, on the unseen sample's model, with rows written by hand: alike reminders decided
//! together, with a few named to check in full. And the guard: a batch never holds or counts a decision on a record
//! the reader can't read, each decision in it is refused or done on its own terms with its own line in the audit log,
//! and a batch can't decide what the person may not. Needs `docker compose up` in `deploy/`.

use crate::store;
use postgres::{Client, NoTls};
use sepia_engine::{Actor, Engine, actors};
use sepia_ontology::{Compiled, Inputs, compile_full};
use serde_json::{Value, json};

const KEY: &str = "batch:Invoice.send_reminder";

/// Six overdue invoices fiona may read, over the 5,000 EUR a reminder needs a person for, and three above her.
const DATA: &str = r#"
INSERT INTO sepia.model_versions (version, language, model) VALUES ('{version}', '0.1', '{}');
INSERT INTO sepia.syncs (version) VALUES ('{version}');
INSERT INTO objects."Customer" (_id, _source, _level, _first_sync, _last_change, customer_number, name, city, country, payment_terms_days, blocked, contact_email) VALUES
    ('erp:10095', 'erp', 1, 1, 1, '10095', 'Hansa Antrieb AG', 'Hamburg', 'DE', 30, false, 'ap-dept@hansa.example');
INSERT INTO objects."Invoice" (_id, _source, _level, _first_sync, _last_change, invoice_number, invoiced_on, due_date, amount__amount, amount__currency, paid__amount, paid__currency, currency, dunning_level, cancelled) VALUES
    ('erp:700001', 'erp', 1, 1, 1, '700001', '2026-08-01', '2026-09-01', 12400.00, 'EUR', 0.00, 'EUR', 'EUR', 1, false),
    ('erp:700002', 'erp', 1, 1, 1, '700002', '2026-08-01', '2026-09-01', 9100.00, 'EUR', 0.00, 'EUR', 'EUR', 1, false),
    ('erp:700003', 'erp', 1, 1, 1, '700003', '2026-08-01', '2026-09-01', 8000.00, 'EUR', 0.00, 'EUR', 'EUR', 1, false),
    ('erp:700004', 'erp', 1, 1, 1, '700004', '2026-08-01', '2026-09-01', 7000.00, 'EUR', 0.00, 'EUR', 'EUR', 1, false),
    ('erp:700005', 'erp', 1, 1, 1, '700005', '2026-08-01', '2026-09-01', 6000.00, 'EUR', 0.00, 'EUR', 'EUR', 1, false),
    ('erp:700006', 'erp', 1, 1, 1, '700006', '2026-08-01', '2026-09-01', 5500.00, 'EUR', 0.00, 'EUR', 'EUR', 1, false),
    ('erp:800001', 'erp', 2, 1, 1, '800001', '2026-08-01', '2026-09-01', 99000.00, 'EUR', 0.00, 'EUR', 'EUR', 1, false),
    ('erp:800002', 'erp', 2, 1, 1, '800002', '2026-08-01', '2026-09-01', 98000.00, 'EUR', 0.00, 'EUR', 'EUR', 1, false),
    ('erp:800003', 'erp', 2, 1, 1, '800003', '2026-08-01', '2026-09-01', 97000.00, 'EUR', 0.00, 'EUR', 'EUR', 1, false);
INSERT INTO sepia.links (from_type, link, from_id, to_type, to_id) VALUES
    ('Invoice', 'customer', 'erp:700001', 'Customer', 'erp:10095'), ('Invoice', 'customer', 'erp:700002', 'Customer', 'erp:10095'),
    ('Invoice', 'customer', 'erp:700003', 'Customer', 'erp:10095'), ('Invoice', 'customer', 'erp:700004', 'Customer', 'erp:10095'),
    ('Invoice', 'customer', 'erp:700005', 'Customer', 'erp:10095'), ('Invoice', 'customer', 'erp:700006', 'Customer', 'erp:10095'),
    ('Invoice', 'customer', 'erp:800001', 'Customer', 'erp:10095'), ('Invoice', 'customer', 'erp:800002', 'Customer', 'erp:10095'),
    ('Invoice', 'customer', 'erp:800003', 'Customer', 'erp:10095');
"#;

const MINE: [&str; 6] = ["Invoice/erp:700001", "Invoice/erp:700002", "Invoice/erp:700003", "Invoice/erp:700004", "Invoice/erp:700005", "Invoice/erp:700006"];
const ABOVE: [&str; 3] = ["Invoice/erp:800001", "Invoice/erp:800002", "Invoice/erp:800003"];

struct Fixture {
    compiled: Compiled,
    name: String,
    dsn: String,
}

impl Fixture {
    fn new() -> Self {
        let model = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../samples/unseen/model/ontology.yaml")).unwrap();
        // Its reminder calls the mail system, so the mail profile comes with it.
        let mail = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../samples/unseen/model/connectors/mail.yaml")).unwrap();
        let compiled = compile_full(&Inputs { ontology: model, bindings: None, connectors: vec![("mail".to_string(), mail)] })
            .unwrap_or_else(|outcome| panic!("unseen's model doesn't compile: {:#?}", outcome.errors));
        let (name, dsn) = store::seeded("batch", &compiled.ontology, &DATA.replace("{version}", &compiled.version));
        Self { compiled, name, dsn }
    }

    fn client(&self) -> Client {
        Client::connect(&self.dsn, NoTls).unwrap()
    }

    fn engine(&self) -> Engine<'_> {
        Engine::open(&self.compiled, &self.dsn).unwrap()
    }

    fn actor(&self, engine: &mut Engine<'_>, id: &str, kind: &str, level: &str, compartments: &[&str]) -> Actor {
        let compartments: Vec<String> = compartments.iter().map(|c| c.to_string()).collect();
        let token = actors::add(&mut self.client(), &self.compiled.ontology, id, kind, level, &compartments, None).unwrap();
        engine.authenticate(&token).unwrap()
    }

    fn state(&self, run: i64) -> String {
        self.client().query_one("SELECT state FROM sepia.runs WHERE id = $1", &[&run]).unwrap().get(0)
    }

    /// The lines the audit log holds for this person's calls of this tool, oldest first, as their args and outcome.
    fn audited(&self, actor: &str, tool: &str) -> Vec<(Value, String)> {
        let rows = self.client().query("SELECT args, outcome FROM sepia.audit WHERE actor_id = $1 AND tool = $2 ORDER BY id", &[&actor, &tool]).unwrap();
        rows.iter().map(|r| (r.get(0), r.get(1))).collect()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        store::drop(&self.name);
    }
}

/// A reminder proposed on an invoice, which waits for a person because it's over 5,000 EUR.
fn propose(e: &mut Engine<'_>, by: &Actor, object: &str) -> i64 {
    let ran = e.call(by, "run_action", &json!({ "object": object, "action": "send_reminder", "params": {}, "reason": "Overdue, and over the limit.", "key": format!("k-{object}") }));
    assert_eq!(ran["state"], "waiting", "{ran}");
    ran["run"].as_i64().unwrap()
}

fn batches(e: &mut Engine<'_>, reader: &Actor) -> Value {
    let seen = e.call(reader, "batches", &json!({}));
    assert!(seen.get("error").is_none(), "{seen}");
    seen
}

fn runs(batch: &Value) -> Vec<i64> {
    batch["members"].as_array().unwrap().iter().map(|m| m["run"].as_i64().unwrap()).collect()
}

#[test]
fn alike_reminders_are_decided_together_with_a_few_named_to_check() {
    let f = Fixture::new();
    let mut e = f.engine();
    let pat = f.actor(&mut e, "pat", "person", "internal", &["finance"]);
    let fiona = f.actor(&mut e, "fiona", "person", "internal", &["finance"]);
    let ids: Vec<i64> = MINE.iter().map(|o| propose(&mut e, &pat, o)).collect();

    // Six alike reminders wait on fiona, as one batch, most at stake first.
    let seen = batches(&mut e, &fiona);
    let all = seen["batches"].as_array().unwrap();
    assert_eq!(all.len(), 1, "{seen}");
    let batch = &all[0];
    assert_eq!(batch["key"], KEY);
    assert_eq!(batch["action"], "send_reminder");
    assert_eq!(batch["type"], "Invoice");
    assert_eq!(batch["count"], 6);
    assert_eq!(runs(batch), ids, "ordered by what's at stake, which is the order they were proposed in here");
    assert_eq!(batch["totals"], json!([{ "amount": 48000.0, "currency": "EUR" }]), "{batch}");
    assert_eq!(batch["from"], json!([{ "name": "pat", "kind": "person", "count": 6 }]));
    assert_eq!(batch["undo"], "irreversible");
    assert_eq!(batch["sends_to"], "mail.payment_reminder");
    // A few to check in full: the most at stake, the least, and one between.
    assert_eq!(batch["samples"], json!([ids[0], ids[3], ids[5]]), "{batch}");
    assert_eq!(batch["members"][0]["record"], "700001");
    assert_eq!(batch["members"][0]["stake"]["amount"]["currency"], "EUR");
    // Each one to check opens as its own decision view.
    for id in batch["samples"].as_array().unwrap() {
        let view = e.call(&fiona, "decision", &json!({ "id": id }));
        assert_eq!(view["impact"]["approvals"]["you_can_decide"], true, "{view}");
    }
    // One batch reads on its own by its key, and a key nothing waits under says so.
    assert_eq!(e.call(&fiona, "batches", &json!({ "key": KEY }))["batches"][0]["count"], 6);
    assert_eq!(e.call(&fiona, "batches", &json!({ "key": "batch:Invoice.nothing" }))["error"], "no_batch");

    // Fiona leaves the last out, after checking it, and approves the other five together.
    let together = &ids[..5];
    let decided = e.call(&fiona, "decide_batch", &json!({ "ids": together, "decision": "approve", "batch": KEY }));
    assert_eq!(decided["decided"], 5, "{decided}");
    assert_eq!(decided["refused"], 0);
    for (one, id) in decided["each"].as_array().unwrap().iter().zip(together) {
        assert_eq!(one["id"], *id);
        assert_eq!(one["state"], "pending", "{one}");
        assert_eq!(f.state(*id), "pending");
    }
    // Each decision is on the record on its own, naming its batch, and so is the batch.
    let lines = f.audited("fiona", "decide");
    assert_eq!(lines.len(), 5, "{lines:?}");
    for ((args, outcome), id) in lines.iter().zip(together) {
        assert_eq!(args["id"], *id);
        assert_eq!(args["batch"], KEY);
        assert_eq!(outcome, "ok");
    }
    let batch_lines = f.audited("fiona", "decide_batch");
    assert_eq!(batch_lines.len(), 1);
    assert_eq!(batch_lines[0].0["ids"], json!(together));
    // Each approval is fiona's own, one per decision.
    let approvals: i64 = f.client().query_one("SELECT count(*) FROM sepia.approvals WHERE person_id = 'fiona' AND decision = 'approved'", &[]).unwrap().get(0);
    assert_eq!(approvals, 5);

    // The one left out still waits, alone, so there's no batch any more.
    assert_eq!(f.state(ids[5]), "waiting");
    assert!(batches(&mut e, &fiona)["batches"].as_array().unwrap().is_empty());

    // Declining together needs no batch to be listed, and each carries the reason.
    let declined = e.call(&fiona, "decide_batch", &json!({ "ids": [ids[5]], "decision": "decline", "note": "Paid on Friday." }));
    assert_eq!(declined["each"][0]["state"], "declined", "{declined}");
    let note: Option<String> = f.client().query_one("SELECT note FROM sepia.approvals WHERE run_id = $1", &[&ids[5]]).unwrap().get(0);
    assert_eq!(note.as_deref(), Some("Paid on Friday."));
}

#[test]
fn guard_a_batch_never_holds_or_counts_a_decision_on_a_record_the_reader_cant_read() {
    let f = Fixture::new();
    let mut e = f.engine();
    let pat = f.actor(&mut e, "pat", "person", "internal", &["finance"]);
    let marta = f.actor(&mut e, "marta", "person", "restricted", &["finance"]);
    let ruth = f.actor(&mut e, "ruth", "person", "restricted", &["finance"]);
    let fiona = f.actor(&mut e, "fiona", "person", "internal", &["finance"]);
    let clara = f.actor(&mut e, "clara", "person", "internal", &[]);
    let mine: Vec<i64> = MINE[..3].iter().map(|o| propose(&mut e, &pat, o)).collect();
    // The three above fiona are the most at stake, so they'd lead the batch if she could see them.
    let above: Vec<i64> = ABOVE.iter().map(|o| propose(&mut e, &marta, o)).collect();

    // Fiona's batch holds only the three she may read, counted and totalled without the others.
    let seen = batches(&mut e, &fiona);
    let batch = &seen["batches"][0];
    assert_eq!(batch["count"], 3, "{seen}");
    assert_eq!(runs(batch), mine);
    assert_eq!(batch["totals"], json!([{ "amount": 29500.0, "currency": "EUR" }]));
    assert_eq!(batch["from"], json!([{ "name": "pat", "kind": "person", "count": 3 }]), "marta isn't named for what fiona can't see");
    let text = seen.to_string();
    for (object, id) in ABOVE.iter().zip(&above) {
        let number = object.split(':').nth(1).unwrap();
        assert!(!text.contains(number), "{number}: {text}");
        assert!(!batch["samples"].as_array().unwrap().contains(&json!(id)));
    }

    // Two of hers and one above her aren't a batch for her, since she sees only two.
    let gone = e.call(&fiona, "decide_batch", &json!({ "ids": [mine[0]], "decision": "approve" }));
    assert_eq!(gone["decided"], 1, "{gone}");
    assert!(batches(&mut e, &fiona)["batches"].as_array().unwrap().is_empty(), "two aren't a batch");

    // Someone cleared for all of it sees all of it: the two left of pat's and marta's three.
    let full = batches(&mut e, &ruth);
    assert_eq!(full["batches"][0]["count"], 5, "{full}");
    assert_eq!(full["batches"][0]["samples"][0], json!(above[0]), "the most at stake leads");

    // Someone who can't read invoices at all has no batch, and marta's own aren't hers to decide.
    assert!(batches(&mut e, &clara)["batches"].as_array().unwrap().is_empty());
    // Marta's own three aren't hers to decide, so only pat's two are, and two aren't a batch.
    let hers = batches(&mut e, &marta);
    assert!(hers["batches"].as_array().unwrap().is_empty(), "{hers}");
}

#[test]
fn guard_each_decision_in_a_batch_is_refused_or_done_on_its_own_terms_with_its_own_audit_line() {
    let f = Fixture::new();
    let mut e = f.engine();
    let pat = f.actor(&mut e, "pat", "person", "internal", &["finance"]);
    let marta = f.actor(&mut e, "marta", "person", "restricted", &["finance"]);
    let fiona = f.actor(&mut e, "fiona", "person", "internal", &["finance"]);
    let fine = propose(&mut e, &pat, MINE[0]);
    let own = propose(&mut e, &fiona, MINE[1]);
    let taken = propose(&mut e, &pat, MINE[2]);
    assert_eq!(e.call(&marta, "decide", &json!({ "id": taken, "decision": "decline", "note": "Not now." }))["state"], "declined");
    let hidden = propose(&mut e, &marta, ABOVE[0]);
    let missing = 999_999;
    let also_fine = propose(&mut e, &pat, MINE[3]);

    let ids = [fine, own, taken, hidden, missing, also_fine];
    let decided = e.call(&fiona, "decide_batch", &json!({ "ids": ids, "decision": "approve", "batch": KEY }));
    assert_eq!(decided["decided"], 2, "{decided}");
    assert_eq!(decided["refused"], 4);
    let each = decided["each"].as_array().unwrap();
    assert_eq!(each.iter().map(|o| o["id"].clone()).collect::<Vec<_>>(), ids.iter().map(|i| json!(i)).collect::<Vec<_>>(), "each, in the order given");
    assert_eq!(each[0]["state"], "pending");
    assert_eq!(each[1]["error"], "own_proposal", "{decided}");
    assert_eq!(each[2]["error"], "already_decided");
    // One about a record above her looks the same as one that doesn't exist.
    assert_eq!(each[3]["error"], "not_found");
    assert_eq!(each[3]["message"], each[4]["message"]);
    assert_eq!(each[3]["fix"], each[4]["fix"]);
    assert_eq!(each[5]["state"], "pending", "a refusal before it doesn't stop it");
    assert!(!decided.to_string().contains("800001"), "{decided}");

    // Only what was hers to decide changed.
    assert_eq!(f.state(fine), "pending");
    assert_eq!(f.state(own), "waiting");
    assert_eq!(f.state(taken), "declined");
    assert_eq!(f.state(hidden), "waiting");
    assert_eq!(f.state(also_fine), "pending");
    let hers: i64 = f.client().query_one("SELECT count(*) FROM sepia.approvals WHERE person_id = 'fiona'", &[]).unwrap().get(0);
    assert_eq!(hers, 2);

    // Each has its own line in the audit log, with its own outcome, and the batch has one of its own.
    let lines = f.audited("fiona", "decide");
    let outcomes: Vec<(Value, &str)> = lines.iter().map(|(args, outcome)| (args["id"].clone(), outcome.as_str())).collect();
    assert_eq!(
        outcomes,
        vec![(json!(fine), "ok"), (json!(own), "refused"), (json!(taken), "refused"), (json!(hidden), "refused"), (json!(missing), "refused"), (json!(also_fine), "ok")]
    );
    assert!(lines.iter().all(|(args, _)| args["batch"] == KEY));
    let batch_lines = f.audited("fiona", "decide_batch");
    assert_eq!(batch_lines.len(), 1);
    assert_eq!(batch_lines[0].1, "ok");
}

#[test]
fn guard_a_batch_cant_decide_what_the_person_may_not() {
    let f = Fixture::new();
    let mut e = f.engine();
    let pat = f.actor(&mut e, "pat", "person", "internal", &["finance"]);
    let clara = f.actor(&mut e, "clara", "person", "internal", &[]);
    let fiona = f.actor(&mut e, "fiona", "person", "internal", &["finance"]);
    let chaser = f.actor(&mut e, "chaser", "agent", "restricted", &["finance"]);
    let ids: Vec<i64> = MINE[..3].iter().map(|o| propose(&mut e, &pat, o)).collect();

    // Someone who can't read invoices can't decide reminders on them, together or not, and learns nothing of them.
    let tried = e.call(&clara, "decide_batch", &json!({ "ids": ids, "decision": "approve" }));
    assert_eq!(tried["decided"], 0, "{tried}");
    assert!(tried["each"].as_array().unwrap().iter().all(|o| o["error"] == "not_found"), "{tried}");
    assert!(!tried.to_string().contains("7000"), "{tried}");

    // An agent isn't eyes, and a model working for fiona only reads: neither decides anything, nor reads batches.
    let mut copilot = fiona.clone();
    copilot.via = Some("copilot".to_string());
    for who in [&chaser, &copilot] {
        let tried = e.call(who, "decide_batch", &json!({ "ids": ids, "decision": "approve" }));
        assert_eq!(tried["error"], "people_only", "{tried}");
        assert_eq!(e.call(who, "batches", &json!({}))["error"], "people_only");
    }
    assert!(f.audited("chaser", "decide").is_empty(), "nothing was tried one by one");

    // What isn't a decision, or isn't a batch, is refused before anything is decided.
    for args in [
        json!({ "ids": ids, "decision": "maybe" }),
        json!({ "ids": [], "decision": "approve" }),
        json!({ "ids": [ids[0], ids[0]], "decision": "approve" }),
        json!({ "ids": (0..101).collect::<Vec<i64>>(), "decision": "approve" }),
        json!({ "ids": "all", "decision": "approve" }),
    ] {
        let tried = e.call(&fiona, "decide_batch", &args);
        assert!(tried.get("error").is_some(), "{args}: {tried}");
        assert!(tried["fix"].as_str().is_some_and(|f| !f.is_empty()), "every refusal says how to fix it: {tried}");
    }
    assert!(f.audited("fiona", "decide").is_empty());
    // Each refused batch is on the record: the five here, and the one the model working for fiona tried.
    assert_eq!(f.audited("fiona", "decide_batch").len(), 6);
    for id in ids {
        assert_eq!(f.state(id), "waiting");
    }
}
