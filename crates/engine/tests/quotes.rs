//! Click to quote, on AdventureWorks's model against real Postgres.
//!
//! Purchase order 4012 was sent to Allenson Cycles, who answered by email that it ships on 2027-01-14. Their order
//! confirmation, a PDF, is confidential and for finance, so Tom, an internal buyer, may read the order and the email but
//! not the PDF. Lena is cleared for both. Expediting is an internal agent, and Auditor an agent cleared for everything.
//!
//! - A value a model read from a document is a proposal: the action waits for a person, whatever eyes it asks and
//!   however sure the model was, unless the agent has earned room to run it alone. A rule's exact read confirms itself.
//! - Accept runs the action, Correct runs it with the person's value and keeps the correction on the record, and the
//!   dossier shows where each value was read.
//! - Guard: a value's passage never tells a reader below its document anything of it, through the dossier, Decisions,
//!   a note's cites, search or an error, and a model never quotes or reads a passage above its clearance.

use crate::store;
use postgres::{Client, NoTls};
use sepia_engine::{Actor, Engine, actors};
use sepia_ontology::{Compiled, compile_full, read_dir};
use serde_json::{Value, json};
use std::path::Path;

const DATA: &str = r#"
INSERT INTO sepia.model_versions (version, language, model) VALUES ('{version}', '0.1', '{}');
INSERT INTO sepia.syncs (version) VALUES ('{version}');
INSERT INTO objects."Supplier" (_id, _source, _level, _first_sync, _last_change, name, account_number, preferred, active, credit_rating) VALUES
    ('erp:1492', 'erp', 1, 1, 1, 'Allenson Cycles', 'ALLENS0001', true, true, 1);
INSERT INTO objects."PurchaseOrder" (_id, _source, _level, _first_sync, _last_change, order_number, placed_on, status, sent_at, supplier_reference) VALUES
    ('erp:4012', 'erp', 1, 1, 1, '4012', '2026-12-02', 'approved', '2026-12-03T10:00:00Z', 'SO-88412');
INSERT INTO sepia.links (from_type, link, from_id, to_type, to_id) VALUES ('PurchaseOrder', 'supplier', 'erp:4012', 'Supplier', 'erp:1492');
"#;

/// The PDF's id, name and words, none of which a reader below it may learn.
const PDF: &str = "so-88412-confirmation";
const PDF_NAME: &str = "Order confirmation SO-88412.pdf";

struct Fixture {
    compiled: Compiled,
    name: String,
    dsn: String,
}

impl Fixture {
    fn new() -> Self {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples/adventureworks");
        let compiled = compile_full(&read_dir(&dir).unwrap()).unwrap_or_else(|o| panic!("AdventureWorks doesn't compile: {:#?}", o.errors));
        let (name, dsn) = store::seeded("quotes", &compiled.ontology, &DATA.replace("{version}", &compiled.version));
        Self { compiled, name, dsn }
    }

    fn client(&self) -> Client {
        Client::connect(&self.dsn, NoTls).unwrap()
    }

    fn engine(&self) -> Engine<'_> {
        Engine::open(&self.compiled, &self.dsn).unwrap()
    }

    fn actor(&self, e: &mut Engine<'_>, id: &str, kind: &str, level: &str, compartments: &[&str]) -> Actor {
        let comps: Vec<String> = compartments.iter().map(|c| c.to_string()).collect();
        let token = actors::add(&mut self.client(), &self.compiled.ontology, id, kind, level, &comps, None).unwrap();
        e.authenticate(&token).unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        store::drop(&self.name);
    }
}

struct Firm {
    lena: Actor,
    tom: Actor,
    expediting: Actor,
    auditor: Actor,
}

/// The people and agents, and the two documents on order 4012, kept by Lena.
fn firm(f: &Fixture, e: &mut Engine<'_>) -> Firm {
    let lena = f.actor(e, "lena", "person", "confidential", &["procurement", "finance"]);
    let tom = f.actor(e, "tom", "person", "internal", &["procurement"]);
    let expediting = f.actor(e, "expediting", "agent", "internal", &["procurement"]);
    let auditor = f.actor(e, "auditor", "agent", "confidential", &["procurement", "finance"]);
    let mail = e.call(
        &lena,
        "ingest_document",
        &json!({
            "id": "mail-po4012",
            "source": "mail",
            "filename": "Re: PO 4012 delivery date.eml",
            "title": "Re: PO 4012 delivery date",
            "mime_type": "message/rfc822",
            "level": "internal",
            "links": [{ "object": "PurchaseOrder/erp:4012" }],
            "chunks": [{ "chunk_index": 0, "page": 1, "text": "Our coating line was down, so your order is delayed. We can now ship on 2027-01-14, and will send the tracking number the same day." }]
        }),
    );
    assert!(mail.get("error").is_none(), "{mail}");
    let pdf = e.call(
        &lena,
        "ingest_document",
        &json!({
            "id": PDF,
            "source": "mail",
            "filename": PDF_NAME,
            "mime_type": "application/pdf",
            "page_count": 2,
            "level": "confidential",
            "compartments": ["finance"],
            "links": [{ "object": "PurchaseOrder/erp:4012" }],
            "chunks": [
                { "chunk_index": 0, "page": 1, "text": "Order confirmation. Our order SO-88412. Your order 4012. Delivery 2027-01-21." },
                { "chunk_index": 1, "page": 2, "text": "Subtotal 17,600.00. Freight 640.00. Total USD 18,240.00." }
            ]
        }),
    );
    assert_eq!(pdf["level"], "confidential", "{pdf}");
    Firm { lena, tom, expediting, auditor }
}

fn propose(e: &mut Engine<'_>, who: &Actor, date: &str, quote: Value, key: &str) -> Value {
    e.call(
        who,
        "run_action",
        &json!({ "object": "PurchaseOrder/erp:4012", "action": "record_supplier_reply", "params": { "promised_date": date }, "quotes": { "promised_date": quote }, "reason": "The supplier gave a date.", "key": key }),
    )
}

fn from_mail(text: &str, sure: f64) -> Value {
    json!({ "cite": "Document/mail-po4012#chunk.0", "text": text, "confidence": sure })
}

fn from_pdf() -> Value {
    json!({ "cite": format!("Document/{PDF}#chunk.0"), "text": "2027-01-21" })
}

/// The promised date's item in the order's values, as this reader reads them.
fn promised(e: &mut Engine<'_>, who: &Actor) -> Value {
    let read = e.call(who, "read", &json!({ "object": "PurchaseOrder/erp:4012", "parts": ["values"] }));
    assert!(read.get("error").is_none(), "{read}");
    read["values"]["values"].as_array().unwrap().iter().find(|v| v["name"] == "promised_date").cloned().unwrap()
}

/// Nothing of the PDF is in what a reader below it got: not its id, its name, that it's a PDF, its page or its words.
fn nothing_of_the_pdf(what: &str, got: &Value) {
    let text = got.to_string();
    for trace in [PDF, PDF_NAME, "application/pdf", "\"pdf\"", "18,240", "17,600", "chunk.1", "\"page\""] {
        assert!(!text.contains(trace), "{what} tells a reader below the PDF `{trace}`: {text}");
    }
}

#[test]
fn a_value_a_model_read_waits_for_a_person_and_shows_its_passage() {
    let f = Fixture::new();
    let mut e = f.engine();
    let firm = firm(&f, &mut e);

    // record_supplier_reply needs no eyes, but a model read the date, so a person confirms it.
    let run = propose(&mut e, &firm.expediting, "2027-01-14", from_mail("2027-01-14", 0.86), "k1");
    assert_eq!(run["state"], "waiting", "{run}");
    let quote = &run["quotes"]["promised_date"];
    assert_eq!(quote["read_by"]["kind"], "model");
    assert_eq!(quote["read_by"]["name"], "expediting");
    assert_eq!(quote["confidence"], 0.86);
    assert_eq!(quote["passage"]["cite"], "Document/mail-po4012#chunk.0");
    assert_eq!(quote["passage"]["kind"], "email");
    assert_eq!(quote["passage"]["page"], 1);
    let start = "Our coating line was down, so your order is delayed. We can now ship on ".chars().count();
    assert_eq!(quote["passage"]["start"], start);
    assert_eq!(quote["passage"]["end"], start + 10);

    // On the dossier, the date waits on the value, to confirm, for Lena and for Tom, who may both read the email.
    for reader in [&firm.lena, &firm.tom] {
        let item = promised(&mut e, reader);
        assert!(item["value"].is_null(), "nothing is written before someone accepts it: {item}");
        assert_eq!(item["read_from"]["state"], "to_confirm", "{item}");
        assert_eq!(item["read_from"]["value"], "2027-01-14");
        assert_eq!(item["read_from"]["run"], run["run"]);
        assert_eq!(item["read_from"]["quote"]["passage"]["page"], 1);
    }

    // Accept runs the action, and the value on the record then shows where it was read.
    let accepted = e.call(&firm.lena, "decide", &json!({ "id": run["run"], "decision": "approve" }));
    assert_eq!(accepted["state"], "done", "{accepted}");
    let item = promised(&mut e, &firm.tom);
    assert_eq!(item["value"], "2027-01-14");
    assert_eq!(item["read_from"]["state"], "confirmed", "{item}");
    assert_eq!(item["read_from"]["quote"]["passage"]["cite"], "Document/mail-po4012#chunk.0");
}

#[test]
fn neither_confidence_nor_calling_itself_a_rule_lets_a_model_s_read_through_but_earned_room_does() {
    let f = Fixture::new();
    let mut e = f.engine();
    let firm = firm(&f, &mut e);

    let sure = propose(&mut e, &firm.expediting, "2027-01-14", from_mail("2027-01-14", 1.0), "sure");
    assert_eq!(sure["state"], "waiting", "a model's certainty decides nothing: {sure}");
    e.call(&firm.expediting, "proposal", &json!({ "id": sure["run"], "withdraw": true }));

    let mut as_rule = from_mail("2027-01-14", 0.5);
    as_rule["rule"] = json!("dates");
    let ruled = propose(&mut e, &firm.expediting, "2027-01-14", as_rule, "rule");
    assert_eq!(ruled["state"], "waiting", "{ruled}");
    assert_eq!(ruled["quotes"]["promised_date"]["read_by"]["kind"], "model", "a model is a model whatever it says");
    e.call(&firm.expediting, "proposal", &json!({ "id": ruled["run"], "withdraw": true }));

    // Room a person gave it on this action, from its record, lets its read go ahead alone.
    f.client()
        .batch_execute(
            "INSERT INTO sepia.agents (id, task, handles, most_runs_per_day) VALUES ('expediting', 'Chase deliveries.', '{}', 10);
             INSERT INTO sepia.agent_room (agent, object_type, action, limits, given_by) VALUES ('expediting', 'PurchaseOrder', 'record_supplier_reply', '[]', 'lena');",
        )
        .unwrap();
    let alone = propose(&mut e, &firm.expediting, "2027-01-14", from_mail("2027-01-14", 0.4), "room");
    assert_eq!(alone["state"], "done", "{alone}");
}

#[test]
fn a_rule_s_exact_read_confirms_itself_and_an_inexact_one_is_refused() {
    let f = Fixture::new();
    let mut e = f.engine();
    let firm = firm(&f, &mut e);
    let loose = propose(&mut e, &firm.tom, "2027-01-14", json!({ "cite": "Document/mail-po4012#chunk.0", "text": "ship on 2027-01-14", "rule": "dates" }), "loose");
    assert_eq!(loose["error"], "not_exact", "{loose}");
    let exact = propose(&mut e, &firm.tom, "2027-01-14", json!({ "cite": "Document/mail-po4012#chunk.0", "text": "2027-01-14", "rule": "dates" }), "exact");
    assert_eq!(exact["state"], "done", "{exact}");
    assert_eq!(exact["quotes"]["promised_date"]["read_by"], json!({ "kind": "rule", "name": "dates" }));
    // Words the passage doesn't hold aren't a quote.
    let made_up = propose(&mut e, &firm.tom, "2027-02-01", from_mail("2027-02-01", 0.9), "made-up");
    assert_eq!(made_up["error"], "not_in_passage", "{made_up}");
}

#[test]
fn correct_runs_the_action_with_the_person_s_value_and_keeps_what_was_read() {
    let f = Fixture::new();
    let mut e = f.engine();
    let firm = firm(&f, &mut e);
    let run = propose(&mut e, &firm.expediting, "2027-01-14", from_mail("2027-01-14", 0.86), "k1");
    let corrected = e.call(&firm.lena, "decide", &json!({ "id": run["run"], "decision": "correct", "params": { "promised_date": "2027-01-21" } }));
    assert_eq!(corrected["state"], "done", "{corrected}");
    assert_eq!(corrected["corrects"], run["run"]);
    let quote = &corrected["quotes"]["promised_date"];
    assert_eq!(quote["read_by"], json!({ "kind": "person", "name": "lena" }));
    assert_eq!(quote["corrects"], run["run"]);
    assert_eq!(quote["read_value"], "2027-01-14");
    assert_eq!(quote["passage"]["cite"], "Document/mail-po4012#chunk.0");
    let declined = e.call(&firm.lena, "proposal", &json!({ "id": run["run"] }));
    assert_eq!(declined["state"], "declined");
    let item = promised(&mut e, &firm.tom);
    assert_eq!(item["value"], "2027-01-21");
    assert_eq!(item["read_from"]["state"], "confirmed", "{item}");
    // Only what was read from a document is corrected here.
    let again = propose(&mut e, &firm.expediting, "2027-01-28", from_mail("2027-01-14", 0.5), "k2");
    let refused = e.call(&firm.lena, "decide", &json!({ "id": again["run"], "decision": "correct", "params": { "nothing": 1 } }));
    assert_eq!(refused["error"], "not_quoted", "{refused}");
}

#[test]
fn a_value_s_passage_never_reveals_a_document_above_the_reader() {
    let f = Fixture::new();
    let mut e = f.engine();
    let firm = firm(&f, &mut e);

    // Auditor read the date in the PDF, which Tom may not read.
    let run = propose(&mut e, &firm.auditor, "2027-01-21", from_pdf(), "pdf");
    assert_eq!(run["state"], "waiting", "{run}");
    assert_eq!(run["quotes"]["promised_date"]["passage"]["kind"], "pdf");

    // The dossier: Lena sees the passage, Tom only that its source is withheld.
    let lena = promised(&mut e, &firm.lena);
    assert_eq!(lena["read_from"]["quote"]["passage"]["title"]["untrusted_text"], PDF_NAME);
    let tom = promised(&mut e, &firm.tom);
    assert_eq!(tom["read_from"]["state"], "to_confirm", "{tom}");
    assert_eq!(tom["read_from"]["quote"]["passage"], json!({ "withheld": true }));
    let whole = e.call(&firm.tom, "read", &json!({ "object": "PurchaseOrder/erp:4012" }));
    nothing_of_the_pdf("the dossier's read", &whole);

    // Decisions: the proposal, the queue and the decision view.
    for (tool, args) in [("proposal", json!({ "id": run["run"] })), ("proposals", json!({})), ("decisions", json!({})), ("decision", json!({ "id": run["run"] }))] {
        let got = e.call(&firm.tom, tool, &args);
        nothing_of_the_pdf(tool, &got);
    }
    let seen = e.call(&firm.tom, "proposal", &json!({ "id": run["run"] }));
    assert_eq!(seen["quotes"]["promised_date"]["passage"], json!({ "withheld": true }), "{seen}");

    // Search, and reading the passage itself.
    let found = e.call(&firm.tom, "search_documents", &json!({ "query": "18,240" }));
    assert_eq!(found["total"], 0, "{found}");
    let passage = e.call(&firm.tom, "read_document", &json!({ "id": PDF, "chunk_index": 0 }));
    assert_eq!(passage["error"], "not_found");
    let missing = e.call(&firm.tom, "read_document", &json!({ "id": "no-such-document", "chunk_index": 0 }));
    assert_eq!(passage["message"], missing["message"], "a document above the reader reads as one that isn't there");

    // An error: quoting the PDF is refused in the same words as quoting nothing at all.
    let quoting = propose(&mut e, &firm.tom, "2027-01-21", from_pdf(), "tom-pdf");
    let nothing = propose(&mut e, &firm.tom, "2027-01-21", json!({ "cite": "Document/no-such-document#chunk.0", "text": "2027-01-21" }), "tom-none");
    assert_eq!(quoting["error"], "not_found", "{quoting}");
    assert_eq!(quoting, nothing, "an error says nothing of a document above the reader");
    nothing_of_the_pdf("the refusal", &quoting);

    // A note's cites: an agent's answer citing the PDF's total, written where Tom may read the answer.
    f.client()
        .execute(
            "INSERT INTO sepia.comments (object, author, text, facts, answers, level, compartments) VALUES ('PurchaseOrder/erp:4012', 'auditor', 'The total is [[1]].', $1, 0, 1, '{procurement}')",
            &[&json!([{ "id": 1, "value": "Total USD 18,240.00.", "shown": "Total USD 18,240.00.", "source": { "tool": "read_document", "part": format!("Document/{PDF}#chunk.1"), "path": "/chunks/0/text" } }])],
        )
        .unwrap();
    let answer = |e: &mut Engine<'_>, who: &Actor| -> Value {
        let read = e.call(who, "read", &json!({ "object": "PurchaseOrder/erp:4012", "parts": ["history"] }));
        read["history"]["events"].as_array().unwrap().iter().find(|ev| ev["kind"] == "answer").cloned().unwrap()
    };
    let for_lena = answer(&mut e, &firm.lena);
    assert_eq!(for_lena["facts"][0]["passage"]["page"], 2, "{for_lena}");
    let for_tom = answer(&mut e, &firm.tom);
    assert_eq!(for_tom["facts"][0], json!({ "id": 1, "withheld": true }), "{for_tom}");
    nothing_of_the_pdf("a note's cites", &for_tom);
}

#[test]
fn a_model_never_reads_or_quotes_a_passage_above_its_clearance() {
    let f = Fixture::new();
    let mut e = f.engine();
    let firm = firm(&f, &mut e);
    // Expediting is internal: the extractor's reads of the PDF come back as nothing, and so does quoting it.
    let read = e.call(&firm.expediting, "read_document", &json!({ "id": PDF }));
    assert_eq!(read["error"], "not_found");
    let found = e.call(&firm.expediting, "search_documents", &json!({ "query": "SO-88412", "object": "PurchaseOrder/erp:4012" }));
    nothing_of_the_pdf("the agent's search", &found);
    let listed = e.call(&firm.expediting, "documents", &json!({ "object": "PurchaseOrder/erp:4012" }));
    assert_eq!(listed["total"], 1, "only the email: {listed}");
    let quoted = propose(&mut e, &firm.expediting, "2027-01-21", from_pdf(), "pdf");
    assert_eq!(quoted["error"], "not_found", "{quoted}");
    nothing_of_the_pdf("the agent's refusal", &quoted);
    // And nothing was proposed.
    let runs: i64 = f.client().query_one("SELECT count(*) FROM sepia.runs", &[]).unwrap().get(0);
    assert_eq!(runs, 0);
}

/// Nothing here knows a business: a small model of leads, where a lead's email gives the day to call back.
const LEADS: &str = r#"
language: "0.1"
levels: [public, internal, confidential, restricted]
object_types:
  Lead:
    meaning: "Someone who might become a client."
    title: name
    key_properties: [callback_on]
    properties:
      name: { type: string, required: true, meaning: "Who the lead is." }
      callback_on: { type: date, meaning: "When to get back in touch." }
    actions:
      set_callback:
        meaning: "Say when to get back in touch."
        use_when: "The lead asked us to call again."
        context: [callback_on]
        params:
          callback_on: { type: date, meaning: "When to get back in touch." }
        effects:
          - set: { callback_on: params.callback_on }
        undo: irreversible
    security:
      read: { level: internal }
      actions:
        set_callback: { run: { level: internal }, eyes: 0 }
"#;

#[test]
fn the_same_holds_on_another_model_where_an_email_gives_a_lead_s_callback_day() {
    let inputs = sepia_ontology::Inputs { ontology: LEADS.to_string(), bindings: None, connectors: Vec::new() };
    let compiled = compile_full(&inputs).unwrap_or_else(|o| panic!("the leads model doesn't compile: {:#?}", o.errors));
    let data = r#"
INSERT INTO sepia.model_versions (version, language, model) VALUES ('{version}', '0.1', '{}');
INSERT INTO sepia.syncs (version) VALUES ('{version}');
INSERT INTO objects."Lead" (_id, _level, _first_sync, _last_change, name) VALUES ('L1', 1, 1, 1, 'Mara Lindqvist');
"#;
    let (name, dsn) = store::seeded("quotes", &compiled.ontology, &data.replace("{version}", &compiled.version));
    let f = Fixture { compiled, name, dsn };
    let mut e = f.engine();
    let pat = f.actor(&mut e, "pat", "person", "internal", &[]);
    let rosa = f.actor(&mut e, "rosa", "person", "confidential", &[]);
    let extractor = f.actor(&mut e, "extractor", "agent", "internal", &[]);
    let auditor = f.actor(&mut e, "auditor", "agent", "confidential", &[]);
    for (who, id, level, text) in [(&pat, "mail-l1", "internal", "Thanks for the call. Please ring me again on 2027-02-03."), (&rosa, "board-minutes", "confidential", "The board meets Mara on 2027-02-10.")] {
        let kept = e.call(who, "ingest_document", &json!({ "id": id, "source": "mail", "filename": format!("{id}.eml"), "mime_type": "message/rfc822", "level": level, "links": [{ "object": "Lead/L1" }], "chunks": [{ "chunk_index": 0, "page": 1, "text": text }] }));
        assert!(kept.get("error").is_none(), "{kept}");
    }
    let callback = |e: &mut Engine<'_>, who: &Actor, date: &str, cite: &str, key: &str| {
        e.call(who, "run_action", &json!({ "object": "Lead/L1", "action": "set_callback", "params": { "callback_on": date }, "quotes": { "callback_on": { "cite": cite, "text": date, "confidence": 0.9 } }, "reason": "They asked.", "key": key }))
    };
    let item = |e: &mut Engine<'_>, who: &Actor| -> Value {
        let read = e.call(who, "read", &json!({ "object": "Lead/L1", "parts": ["values"] }));
        read["values"]["values"].as_array().unwrap().iter().find(|v| v["name"] == "callback_on").cloned().unwrap_or_else(|| panic!("{read}"))
    };
    let run = callback(&mut e, &extractor, "2027-02-03", "Document/mail-l1#chunk.0", "mail");
    assert_eq!(run["state"], "waiting", "set_callback needs no eyes, but a model read the day: {run}");
    let seen = item(&mut e, &pat);
    assert_eq!(seen["read_from"]["state"], "to_confirm", "{seen}");
    assert_eq!(seen["read_from"]["quote"]["passage"]["kind"], "email", "{seen}");
    let gone = e.call(&extractor, "proposal", &json!({ "id": run["run"], "withdraw": true }));
    assert!(gone.get("error").is_none(), "{gone}");
    // Read from the board's minutes, which Pat may not read: only that the source is withheld.
    let above = callback(&mut e, &auditor, "2027-02-10", "Document/board-minutes#chunk.0", "minutes");
    assert_eq!(above["state"], "waiting", "{above}");
    let seen = item(&mut e, &pat);
    assert_eq!(seen["read_from"]["quote"]["passage"], json!({ "withheld": true }), "{seen}");
    let whole = e.call(&pat, "read", &json!({ "object": "Lead/L1" })).to_string();
    assert!(!whole.contains("board-minutes") && !whole.contains("board meets"), "{whole}");
}
