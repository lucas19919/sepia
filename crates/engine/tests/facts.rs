//! What documents say about records, as a person sees and decides it: in Decisions, on the document and on the record,
//! only as far as they may read the document, the record and the property, and only ever through the model's own actions.

use crate::store;
use postgres::{Client, NoTls};
use sepia_engine::{Actor, Engine, actors};
use sepia_ontology::{Compiled, compile_full, read_dir};
use serde_json::{Value, json};
use std::path::Path;

const DATA: &str = r#"
INSERT INTO sepia.model_versions (version, language, model) VALUES ('{version}', '0.1', '{}');
INSERT INTO sepia.syncs (version) VALUES ('{version}');
"#;

const ORDERS: &str = r#"
INSERT INTO objects."Supplier" (_id, _source, _level, _first_sync, _last_change, name, account_number, preferred, active, credit_rating) VALUES
    ('erp:1492', 'erp', 1, 1, 1, 'Bike Parts Co', 'BIKEPA0001', true, true, 1),
    ('erp:1600', 'erp', 2, 1, 1, 'Shaky Frames', 'SHAKYF0001', false, true, 5);
INSERT INTO objects."PurchaseOrder" (_id, _source, _level, _first_sync, _last_change, order_number, placed_on, status, sent_at, promised_date) VALUES
    ('erp:4001', 'erp', 1, 1, 1, 'PO-4001', '2026-01-05', 'approved', now(), '2026-01-20'),
    ('erp:4002', 'erp', 1, 1, 1, 'PO-4002', '2026-01-05', 'approved', now(), NULL);
INSERT INTO sepia.links (from_type, link, from_id, to_type, to_id) VALUES
    ('PurchaseOrder', 'supplier', 'erp:4001', 'Supplier', 'erp:1492'), ('PurchaseOrder', 'supplier', 'erp:4002', 'Supplier', 'erp:1492');
"#;

const CUSTOMERS: &str = r#"
INSERT INTO objects."Customer" (_id, _source, _level, _first_sync, _last_change, customer_number, name, city, country, payment_terms_days, blocked, contact_email) VALUES
    ('erp:1', 'erp', 1, 1, 1, 'K-10422', 'Tannbrück Möbel GmbH', 'Tannbrück', 'DE', 30, false, 'einkauf@tannbrueck.example'),
    ('erp:2', 'erp', 2, 1, 1, 'K-10423', 'Osterkamp Stahl AG', 'Osterkamp', 'DE', 14, false, NULL);
"#;

struct Fixture {
    compiled: Compiled,
    name: String,
    dsn: String,
}

impl Fixture {
    fn new(sample: &str, data: &str) -> Self {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples").join(sample);
        let compiled = compile_full(&read_dir(&dir).unwrap()).unwrap_or_else(|o| panic!("{sample} doesn't compile: {:#?}", o.errors));
        let (name, dsn) = store::seeded("facts", &compiled.ontology, &format!("{}{data}", DATA.replace("{version}", &compiled.version)));
        Self { compiled, name, dsn }
    }

    fn client(&self) -> Client {
        Client::connect(&self.dsn, NoTls).unwrap()
    }

    fn engine(&self) -> Engine<'_> {
        Engine::open(&self.compiled, &self.dsn).unwrap()
    }

    fn actor(&self, e: &mut Engine<'_>, id: &str, level: &str, compartments: &[&str]) -> Actor {
        let comps: Vec<String> = compartments.iter().map(|c| c.to_string()).collect();
        let token = actors::add(&mut self.client(), &self.compiled.ontology, id, "person", level, &comps, None).unwrap();
        e.authenticate(&token).unwrap()
    }

    /// A one-page document that says one thing of one record, filed on it or only naming it. Gives the fact's number.
    #[allow(clippy::too_many_arguments)]
    fn says(&self, document: &str, level: i32, filed: bool, object: &str, property: &str, value: Value, words: &str, stands: &str) -> i64 {
        let (ty, id) = object.split_once('/').unwrap();
        let mut c = self.client();
        c.execute("INSERT INTO sepia.documents (id, source, filename, sha256, level, title, kind) VALUES ($1, 'files', $1, $1, $2, $1, 'contract') ON CONFLICT DO NOTHING", &[&document, &level]).unwrap();
        c.execute("INSERT INTO sepia.passages (source_kind, document_id, chunk_index, page, text) VALUES ('document', $1, 0, 1, $2) ON CONFLICT (document_id, chunk_index) WHERE source_kind = 'document' DO NOTHING", &[&document, &format!("It says: {words}. That is all.")]).unwrap();
        if filed {
            c.execute("INSERT INTO sepia.document_links (document_id, object_type, object_id, role) VALUES ($1, $2, $3, 'attachment') ON CONFLICT DO NOTHING", &[&document, &ty, &id]).unwrap();
        } else {
            c.execute("INSERT INTO sepia.document_mentions (document_id, object_type, object_id, how, property, said, page) VALUES ($1, $2, $3, 'number', 'name', 'x', 1) ON CONFLICT DO NOTHING", &[&document, &ty, &id]).unwrap();
        }
        c.query_one(
            "INSERT INTO sepia.facts (document_id, object_type, object_id, property, label, value, said, chunk_index, quote_start, quote_end, page, stands) VALUES ($1, $2, $3, $4, $4, $5, $6, 0, 9, $7, 1, $8) RETURNING id",
            &[&document, &ty, &id, &property, &value, &words, &(9 + words.chars().count() as i32), &stands],
        )
        .unwrap()
        .get(0)
    }

    fn one(&self, sql: &str) -> Option<String> {
        self.client().query_opt(sql, &[]).unwrap().and_then(|r| r.get(0))
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        store::drop(&self.name);
    }
}

fn waiting(e: &mut Engine<'_>, who: &Actor, kind: &str) -> (i64, Vec<String>) {
    let out = e.call(who, "decisions", &json!({ "kind": kind }));
    let keys = out["choices"].as_array().unwrap_or_else(|| panic!("{out}")).iter().map(|c| c["key"].as_str().unwrap().to_string()).collect();
    (out["kinds"][kind].as_i64().unwrap_or_else(|| panic!("{out}")), keys)
}

#[test]
fn guard_what_a_document_says_shows_only_to_who_may_read_it_the_record_and_the_value() {
    let f = Fixture::new("unseen/model", CUSTOMERS);
    let mut e = f.engine();
    let marta = f.actor(&mut e, "marta", "confidential", &["finance"]);
    let ben = f.actor(&mut e, "ben", "internal", &[]);
    let open = f.says("contract", 1, true, "Customer/erp:1", "payment_terms_days", json!(21), "within 21 days", "differs");
    let above = f.says("board", 2, true, "Customer/erp:1", "payment_terms_days", json!(60), "sixty days", "differs");
    let record = f.says("other", 1, false, "Customer/erp:2", "payment_terms_days", json!(90), "ninety days", "differs");
    let property = f.says("contract", 1, true, "Customer/erp:1", "contact_email", json!("ida@tannbrueck.example"), "ida@tannbrueck.example", "differs");
    let key = |id: i64| format!("fact:{id}");

    assert_eq!(waiting(&mut e, &marta, "differs"), (4, vec![key(open), key(above), key(record), key(property)]));
    assert_eq!(waiting(&mut e, &ben, "differs"), (1, vec![key(open)]));
    let all = e.call(&ben, "decisions", &json!({})).to_string();
    for hidden in ["board", "sixty", "Osterkamp", "ida@", "contact_email"] {
        assert!(!all.contains(hidden), "Ben's Decisions say {hidden}: {all}");
    }
    // Asked for by its number, one he may not read is one that isn't there.
    let missing = e.call(&ben, "fact", &json!({ "id": 999 }));
    assert_eq!(missing["error"], "not_found");
    for id in [above, record, property] {
        assert_eq!(e.call(&ben, "fact", &json!({ "id": id })), missing);
        assert_eq!(e.call(&ben, "decide_facts", &json!({ "ids": [id], "decision": "keep" }))["error"], "not_found");
        assert_eq!(e.call(&ben, "decide_facts", &json!({ "ids": [open, id], "decision": "keep" }))["error"], "not_found");
        assert_eq!(e.call(&ben, "decide_facts", &json!({ "ids": [open], "keep": [id], "decision": "use" }))["error"], "not_found");
    }
    let says = |e: &mut Engine<'_>, who: &Actor, document: &str| e.call(who, "document_says", &json!({ "document": document }));
    assert_eq!(says(&mut e, &marta, "contract")["says"].as_array().unwrap().len(), 2);
    let his = says(&mut e, &ben, "contract");
    assert_eq!((his["says"].as_array().unwrap().len(), his["says"][0]["holds"]["value"].clone()), (1, json!(30)), "{his}");
    assert_eq!(says(&mut e, &ben, "board")["error"], "not_found");
    assert_eq!(says(&mut e, &ben, "other")["says"], json!([]), "he may read the document, and not that it's about someone above him");

    // The record says it beside its value, to each as they may read it.
    let on_record = |e: &mut Engine<'_>, who: &Actor| -> Vec<(String, Value)> {
        let out = e.call(who, "read", &json!({ "object": "Customer/erp:1" }));
        let values = out["values"]["values"].as_array().unwrap_or_else(|| panic!("{out}")).clone();
        values.iter().filter(|v| !v["document_says"].is_null()).map(|v| (v["name"].as_str().unwrap().to_string(), v["document_says"]["value"].clone())).collect()
    };
    assert_eq!(on_record(&mut e, &ben), [("payment_terms_days".to_string(), json!(21))]);
    assert_eq!(on_record(&mut e, &marta).len(), 2);

    // A record raised above him takes it with it at once.
    f.client().execute("UPDATE objects.\"Customer\" SET _level = 2 WHERE _id = 'erp:1'", &[]).unwrap();
    assert_eq!(waiting(&mut e, &ben, "differs"), (0, vec![]));
    assert_eq!(e.call(&ben, "fact", &json!({ "id": open })), missing);
}

#[test]
fn guard_a_record_says_which_documents_mention_it_only_as_far_as_each_may_be_read() {
    let f = Fixture::new("unseen/model", CUSTOMERS);
    let mut e = f.engine();
    let marta = f.actor(&mut e, "marta", "confidential", &["finance"]);
    let ben = f.actor(&mut e, "ben", "internal", &[]);
    f.says("minutes", 1, false, "Customer/erp:1", "payment_terms_days", json!(30), "Tannbrück Möbel wants the spring order in May", "same");
    f.says("board", 2, false, "Customer/erp:1", "payment_terms_days", json!(30), "Tannbrück Möbel is up for sale", "same");
    f.says("contract", 1, true, "Customer/erp:1", "payment_terms_days", json!(30), "within 30 days", "same");
    f.says("letter", 1, false, "Customer/erp:2", "payment_terms_days", json!(14), "within 14 days", "same");
    f.client().batch_execute("UPDATE sepia.document_mentions SET chunk_index = 0, said = 'Tannbrück Möbel'").unwrap();
    let named = |e: &mut Engine<'_>, who: &Actor| {
        let out = e.call(who, "mentioned_in", &json!({ "object": "Customer/erp:1" }));
        let mut ids: Vec<String> = out["mentioned_in"].as_array().unwrap_or_else(|| panic!("{out}")).iter().map(|m| m["document"]["id"].as_str().unwrap().to_string()).collect();
        ids.sort();
        (ids, out)
    };
    // One that's filed on the record isn't only a mention, and one the reader can't read isn't there.
    assert_eq!(named(&mut e, &marta).0, ["board", "minutes"]);
    let (his, out) = named(&mut e, &ben);
    assert_eq!(his, ["minutes"]);
    assert!(!out.to_string().contains("sale"), "{out}");
    let one = &out["mentioned_in"][0];
    assert_eq!((one["said"]["untrusted_text"].as_str(), one["passage"]["start"].as_i64(), one["passage"]["end"].as_i64()), (Some("It says: Tannbrück Möbel wants the spring order in May. That is all."), Some(9), Some(24)), "{one}");
    assert_eq!(e.call(&ben, "mentioned_in", &json!({ "object": "Customer/erp:2" }))["error"], "not_found");

    // Said not to mean this record, it's gone for everyone.
    assert_eq!(e.call(&ben, "decide_mention", &json!({ "document": "minutes", "object": "Customer/erp:1", "right": false }))["state"], "rejected");
    assert!(named(&mut e, &ben).0.is_empty());
    assert_eq!(named(&mut e, &marta).0, ["board"]);
}

#[test]
fn using_what_a_confirmation_says_runs_the_models_own_action_and_keeps_where_it_was_read() {
    let f = Fixture::new("adventureworks", ORDERS);
    let mut e = f.engine();
    let marta = f.actor(&mut e, "marta", "confidential", &["procurement"]);
    let fact = f.says("confirmation", 1, false, "PurchaseOrder/erp:4001", "promised_date", json!("2026-01-27"), "27 January 2026", "differs");
    let shown = e.call(&marta, "fact", &json!({ "id": fact }));
    assert_eq!((shown["value"].as_str(), shown["holds"]["value"].as_str(), shown["use"]["action"].as_str(), shown["you_can_decide"].as_bool()), (Some("2026-01-27"), Some("2026-01-20"), Some("record_supplier_reply"), Some(true)), "{shown}");
    assert_eq!((shown["passage"]["page"].as_i64(), shown["passage"]["start"].as_i64()), (Some(1), Some(9)), "{shown}");

    // Neither an agent nor the copilot decides, and neither changes the order.
    for (who, why) in [(Actor { kind: "agent".to_string(), ..marta.clone() }, "people_only"), (Actor { via: Some("copilot".to_string()), ..marta.clone() }, "reads_only")] {
        assert_eq!(e.call(&who, "decide_facts", &json!({ "ids": [fact], "decision": "use" }))["error"], why);
    }
    assert_eq!(f.one("SELECT promised_date::text FROM objects.\"PurchaseOrder\" WHERE _id = 'erp:4001'").as_deref(), Some("2026-01-20"));

    let done = e.call(&marta, "decide_facts", &json!({ "ids": [fact], "decision": "use" }));
    assert_eq!((done["state"].as_str(), done["runs"][0]["action"].as_str()), (Some("done"), Some("record_supplier_reply")), "{done}");
    assert_eq!(f.one("SELECT promised_date::text FROM objects.\"PurchaseOrder\" WHERE _id = 'erp:4001'").as_deref(), Some("2026-01-27"));
    assert_eq!(f.one("SELECT concat_ws(' ', document_id, read_by_kind, read_by, quote_start) FROM sepia.run_quotes").as_deref(), Some("confirmation rule Sepia 9"));
    assert_eq!(f.one("SELECT concat_ws(' ', state, decided_by) FROM sepia.facts").as_deref(), Some("accepted marta"));
    assert_eq!(waiting(&mut e, &marta, "differs").0, 0);
    assert_eq!(e.call(&marta, "decide_facts", &json!({ "ids": [fact], "decision": "keep" }))["error"], "already_decided");
    // The value on the order says which document it's from.
    let read = e.call(&marta, "read", &json!({ "object": "PurchaseOrder/erp:4001" }));
    let promised = read["values"]["values"].as_array().unwrap().iter().find(|v| v["name"] == "promised_date").unwrap().clone();
    assert_eq!(promised["read_from"]["quote"]["passage"]["id"], "confirmation", "{promised}");
}

#[test]
fn using_one_value_can_keep_the_others_out_in_the_same_step() {
    let f = Fixture::new("adventureworks", ORDERS);
    let mut e = f.engine();
    let marta = f.actor(&mut e, "marta", "confidential", &["procurement"]);
    let date = f.says("confirmation", 1, false, "PurchaseOrder/erp:4001", "promised_date", json!("2026-01-27"), "27 January 2026", "differs");
    let ship = f.says("confirmation", 1, false, "PurchaseOrder/erp:4001", "ship_date", json!("2026-01-22"), "22 January 2026", "differs");
    let elsewhere = f.says("letter", 1, true, "Supplier/erp:1492", "credit_rating", json!(3), "rating 3", "differs");
    let states = || f.one("SELECT string_agg(state, ' ' ORDER BY id) FROM sepia.facts");

    // Only beside `use`, and only about the same record.
    for (args, why) in [
        (json!({ "ids": [date], "keep": [ship], "decision": "not_about" }), "bad_decision"),
        (json!({ "ids": [date], "keep": [elsewhere], "decision": "use" }), "one_at_a_time"),
    ] {
        assert_eq!(e.call(&marta, "decide_facts", &args)["error"], why, "{args}");
    }
    assert_eq!(states().as_deref(), Some("found found found"));

    // One that's in both is used.
    let done = e.call(&marta, "decide_facts", &json!({ "ids": [date], "keep": [ship, date], "decision": "use" }));
    assert_eq!(done["state"], "done", "{done}");
    assert_eq!(states().as_deref(), Some("accepted kept found"));
}

#[test]
fn a_new_value_waits_only_where_an_action_can_add_it_and_a_person_can_say_no() {
    let f = Fixture::new("adventureworks", ORDERS);
    let mut e = f.engine();
    let marta = f.actor(&mut e, "marta", "confidential", &["procurement"]);
    let date = f.says("confirmation", 1, false, "PurchaseOrder/erp:4002", "promised_date", json!("2026-02-03"), "3 February 2026", "new");
    // No action sets a supplier's order desk address, so nobody could add it.
    f.says("letter", 1, true, "Supplier/erp:1492", "contact_email", json!("desk@bikeparts.example"), "desk@bikeparts.example", "new");
    let out = e.call(&marta, "decisions", &json!({ "kind": "new_values" }));
    assert_eq!((out["matching"].as_i64(), out["choices"][0]["count"].as_i64(), out["choices"][0]["opens"]["document"].as_str()), (Some(1), Some(1), Some("confirmation")), "{out}");
    let listed = e.call(&marta, "document_says", &json!({ "document": "letter" }));
    assert_eq!((listed["says"][0]["stands"].as_str(), listed["says"][0]["can_use"].as_bool()), (Some("new"), Some(false)), "{listed}");

    // Not about this order: the document didn't mean it, so its mention goes, and what it said with it.
    let no = e.call(&marta, "decide_facts", &json!({ "ids": [date], "decision": "not_about" }));
    assert_eq!(no["state"], "rejected", "{no}");
    assert_eq!(f.one("SELECT state FROM sepia.document_mentions").as_deref(), Some("rejected"));
    assert_eq!(f.one("SELECT count(*)::text FROM sepia.facts WHERE document_id = 'confirmation'").as_deref(), Some("0"));
    assert_eq!(waiting(&mut e, &marta, "new_values").0, 0);

    // One that differs and that nothing here can change still shows, to be put right where it's from, or kept.
    let other = f.says("letter", 1, true, "Supplier/erp:1492", "credit_rating", json!(3), "rating 3", "differs");
    assert_eq!(waiting(&mut e, &marta, "differs").1, [format!("fact:{other}")]);
    assert_eq!(e.call(&marta, "decide_facts", &json!({ "ids": [other], "decision": "use" }))["error"], "no_action");
    assert_eq!(e.call(&marta, "decide_facts", &json!({ "ids": [other], "decision": "keep" }))["state"], "kept");
    assert_eq!(waiting(&mut e, &marta, "differs").0, 0);
}

/// The records a search for some words finds.
fn found(e: &mut Engine<'_>, who: &Actor, words: &str) -> Vec<String> {
    let out = e.call(who, "search", &json!({ "query": words, "types": ["Customer"] }));
    out["results"].as_array().unwrap_or_else(|| panic!("{out}")).iter().map(|h| h["object"].as_str().unwrap().to_string()).collect()
}

#[test]
fn guard_a_records_other_name_finds_it_and_shows_only_to_who_may_read_it() {
    let f = Fixture::new("unseen/model", CUSTOMERS);
    let mut e = f.engine();
    let marta = f.actor(&mut e, "marta", "confidential", &["finance"]);
    let ben = f.actor(&mut e, "ben", "internal", &[]);
    f.says("letter", 1, false, "Customer/erp:2", "payment_terms_days", json!(14), "Lindenwerk pays within 14 days", "same");
    f.client().batch_execute("UPDATE sepia.documents SET named_at = now()").unwrap();
    let name = |e: &mut Engine<'_>, who: &Actor, object: &str, name: &str, remove: bool| e.call(who, "set_other_name", &json!({ "object": object, "name": name, "remove": remove }));

    let given = name(&mut e, &marta, "Customer/erp:2", " Lindenwerk ", false);
    assert_eq!((given["other_names"][0]["name"]["untrusted_text"].as_str(), given["other_names"][0]["by"].as_str()), (Some("Lindenwerk"), Some("marta")), "{given}");
    assert_eq!(found(&mut e, &marta, "Lindenwerk"), ["Customer/erp:2"]);
    assert_eq!(f.one("SELECT id FROM sepia.documents WHERE named_at IS NULL").as_deref(), Some("letter"), "documents that say it are looked through again");
    // The record is above Ben, and so is what else it's called.
    assert!(found(&mut e, &ben, "Lindenwerk").is_empty());
    let missing = name(&mut e, &ben, "Customer/erp:999", "Anything", false);
    assert_eq!(missing["error"], "not_found");
    assert_eq!(name(&mut e, &ben, "Customer/erp:2", "Anything", false)["error"], "not_found");

    // Its own name isn't another one, nor is the same one twice, and neither an agent nor the copilot gives one.
    assert_eq!(name(&mut e, &marta, "Customer/erp:2", "osterkamp stahl ag", false)["error"], "already_named");
    assert_eq!(name(&mut e, &marta, "Customer/erp:2", "lindenwerk", false)["error"], "already_named");
    assert_eq!(name(&mut e, &marta, "Customer/erp:2", "%", false)["error"], "bad_name");
    assert_eq!(name(&mut e, &Actor { kind: "agent".to_string(), ..marta.clone() }, "Customer/erp:1", "Tanne", false)["error"], "people_only");
    assert_eq!(name(&mut e, &Actor { via: Some("copilot".to_string()), ..marta.clone() }, "Customer/erp:1", "Tanne", false)["error"], "reads_only");

    // Taken off, nothing is found by it.
    assert_eq!(name(&mut e, &marta, "Customer/erp:2", "LINDENWERK", true)["other_names"], json!([]));
    assert!(found(&mut e, &marta, "Lindenwerk").is_empty());
}

#[test]
fn a_link_says_where_its_from_and_since_when_unless_it_was_there_from_the_start() {
    let f = Fixture::new("adventureworks", ORDERS);
    f.client()
        .batch_execute(&format!(
            "INSERT INTO sepia.syncs (version, started_at) VALUES ('{0}', '2026-03-03 08:00+00');
             INSERT INTO sepia.history (sync_id, object_type, object_id, property, new_value, source) VALUES
                 (1, 'PurchaseOrder', 'erp:4001', 'link:supplier', '\"erp:1492\"', 'erp'), (2, 'PurchaseOrder', 'erp:4002', 'link:supplier', '\"erp:1492\"', 'erp');",
            f.compiled.version
        ))
        .unwrap();
    let mut e = f.engine();
    let marta = f.actor(&mut e, "marta", "confidential", &["procurement"]);
    let from = |e: &mut Engine<'_>, object: &str, link: &str| {
        let out = e.call(&marta, "read", &json!({ "object": object, "parts": ["links"] }));
        out["links"]["links"].as_array().unwrap_or_else(|| panic!("{out}")).iter().find(|l| l["link"] == link).unwrap_or_else(|| panic!("{out}"))["first"].as_array().unwrap().iter().map(|r| (r["from"]["source"].clone(), r["from"]["since"].clone())).collect::<Vec<_>>()
    };
    assert_eq!(from(&mut e, "PurchaseOrder/erp:4001", "supplier"), [(json!("erp"), Value::Null)]);
    assert_eq!(from(&mut e, "PurchaseOrder/erp:4002", "supplier"), [(json!("erp"), json!("2026-03-03"))]);
    // The same from the other end.
    assert_eq!(from(&mut e, "Supplier/erp:1492", "orders"), [(json!("erp"), Value::Null), (json!("erp"), json!("2026-03-03"))]);
}
