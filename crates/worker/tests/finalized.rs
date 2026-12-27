//! Finalized documents: the billing pack, installed with CRM, on maritime. An invoice is numbered
//! without gaps when it's finalized, frozen with its lines, and kept with a PDF/A-3 that carries its Factur-X; after
//! that only the corrections its app names run on it. Its PDF is kept at the level of everything it shows, so someone
//! who may open the invoice but not its prices doesn't get it, and a draft takes no number. Nothing here knows a
//! business beyond the pack's names.
//!
//! Needs the containers from `docker compose up` in `deploy/`, and Python with the connectors' packages (Jinja2,
//! ReportLab, pypdf, lxml, Pillow).
//!
//! Rosa manages Sepia, cleared for everything. Fiona is at confidential, which billing's prices need. Clara is at
//! internal: she reads invoices but not their prices. Paul is at public, and reads no invoice.

use crate::apps::{World, done, made, run};
use crate::mail::repo;
use sepia_engine::Engine;
use serde_json::{Value, json};

/// The firm's profile, as a manager sets it in Settings.
fn firm(tax: bool) -> Value {
    json!({
        "legal_name": "Studio Beispiel",
        "street": "Musterweg 5",
        "postcode": "10115",
        "city": "Berlin",
        "country": "DE",
        "tax_number": if tax { "12/345/67890" } else { "" },
        "vat_id": if tax { "DE123456789" } else { "" },
        "iban": "DE89 3704 0044 0532 0130 00",
        "bic": "COBADEFFXXX",
        "default_tax_rate": 19,
        "payment_days": 14,
        "datev_consultant": "1234567",
        "datev_client": "12345",
    })
}

fn set_firm(e: &mut Engine<'_>, w: &World, tax: bool) {
    let rosa = w.person(e, "rosa");
    let set = sepia_engine::settings::change(e, &rosa, &json!({ "do": "set_firm", "firm": firm(tax) }));
    assert!(set.get("error").is_none(), "{set}");
}

/// A draft invoice for a client, with two lines: 12.5 hours at 95 and one flat 2400. `link` is what CRM's Client is
/// called where it's installed.
fn draft(e: &mut Engine<'_>, w: &World, invoice: &str, (link, client): (&str, &str), key: &str) -> String {
    let fiona = w.person(e, "fiona");
    let made = made(&done(run(e, &fiona, json!({ "type": invoice }), "new", json!({ "name": format!("Website {key}"), link: client }), &format!("{key}-new"))));
    done(run(e, &fiona, json!({ "object": made }), "add_line", json!({ "name": "Konzeption", "quantity": 12.5, "unit": "hour", "unit_price": { "amount": 95, "currency": "EUR" } }), &format!("{key}-l1")));
    done(run(e, &fiona, json!({ "object": made }), "add_line", json!({ "name": "Umsetzung", "quantity": 1, "unit": "flat", "unit_price": { "amount": 2400, "currency": "EUR" } }), &format!("{key}-l2")));
    made
}

fn pdf_of(e: &mut Engine<'_>, w: &World, who: &str, object: &str, document: &Value) -> Value {
    let actor = w.person(e, who);
    e.call(&actor, "attachment_file", &json!({ "object": object, "document": document }))
}

fn decoded(file: &Value) -> Vec<u8> {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD.decode(file["content_base64"].as_str().unwrap()).unwrap()
}

/// CRM, then billing, installed as changes. `joins` renames what the sample already has.
fn install(w: &World, crm_joins: Value, billing_joins: Value) {
    w.change(json!({ "install_app": "crm", "joins": crm_joins }));
    w.change(json!({ "install_app": "billing", "joins": billing_joins }));
}

fn year() -> String {
    // The number's year is the store's, which is the test's.
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
    (1970 + (now / 31_556_952)).to_string()
}

#[test]
fn on_maritime_a_finalized_invoice_is_numbered_frozen_and_kept_with_its_pdf_at_the_level_of_its_prices() {
    std::env::set_current_dir(repo()).unwrap();
    let w = World::new("samples/maritime/model", "");
    install(&w, json!({}), json!({}));
    let live = w.live_model();
    let mut e = Engine::open(&live, &w.store).unwrap();
    e.worker = Some(w.worker());
    set_firm(&mut e, &w, true);
    let fiona = w.person(&mut e, "fiona");
    let client = made(&done(run(&mut e, &fiona, json!({ "type": "Client" }), "new", json!({ "name": "Kunde GmbH", "email": "ap@kunde.example", "street": "Hauptstraße 1", "postcode": "80331", "city": "München" }), "client-1")));

    // A draft takes no number.
    let invoice = draft(&mut e, &w, "Invoice", ("client", &client), "inv-1");
    assert_eq!(w.count("SELECT count(*) FROM sepia.sequences"), 0);
    let finalized = done(run(&mut e, &fiona, json!({ "object": invoice }), "finalize", json!({}), "inv-1-final"));
    let f = &finalized["finalized"];
    let number = format!("RE-{}-0001", year());
    assert_eq!(f["number"], number.as_str(), "{finalized}");
    assert_eq!(f["einvoice"]["profile"], "facturx-en16931", "{f}");
    assert_eq!(f["parts"], 2, "its two lines are frozen with it");
    // Its PDF is at confidential, where its prices are.
    assert_eq!(f["level"], "confidential", "{f}");
    let opened = e.call(&fiona, "open", &json!({ "object": invoice }));
    assert_eq!(opened["properties"]["number"], number.as_str(), "{opened}");

    // Fiona gets the PDF, a PDF/A-3 with its Factur-X inside.
    let file = pdf_of(&mut e, &w, "fiona", &invoice, &f["document"]);
    assert!(file.get("error").is_none(), "{file}");
    let bytes = decoded(&file);
    assert!(bytes.starts_with(b"%PDF-1.7"));
    assert!(bytes.windows(12).any(|w| w == b"factur-x.xml"));
    assert_eq!(file["filename"], format!("{number}.pdf"));
    let hash = format!("{:x}", <sha2::Sha256 as sha2::Digest>::digest(&bytes));
    assert_eq!(f["document_sha256"], hash.as_str(), "the bytes kept are the bytes hashed");

    // Clara reads the invoice but not its prices, so she gets no PDF, the same as for a file that isn't there, and is
    // told it's finalized without its document.
    let clara = w.person(&mut e, "clara");
    let hidden = pdf_of(&mut e, &w, "clara", &invoice, &f["document"]);
    let missing = pdf_of(&mut e, &w, "clara", &invoice, &json!("Document/finalized:nothing"));
    assert_eq!(hidden["error"], missing["error"], "{hidden}");
    let seen = e.call(&clara, "finalized", &json!({ "object": invoice }));
    assert_eq!(seen["frozen"], true, "{seen}");
    assert!(seen.get("document").is_none() && seen.get("frozen_sha256").is_none(), "{seen}");
    let listed = e.call(&clara, "attachments", &json!({ "object": invoice }));
    assert_eq!(listed["total"], 0, "{listed}");
    // Paul reads no invoice at all.
    let paul = w.person(&mut e, "paul");
    assert_eq!(e.call(&paul, "finalized", &json!({ "object": invoice }))["error"], "not_found");
    assert_eq!(pdf_of(&mut e, &w, "paul", &invoice, &f["document"])["error"], hidden["error"]);
    // Clara can't finalize one either, since it would show her the prices.
    let other = draft(&mut e, &w, "Invoice", ("client", &client), "inv-2");
    let refused = run(&mut e, &clara, json!({ "object": other }), "finalize", json!({}), "inv-2-clara");
    assert!(refused.get("error").is_some(), "{refused}");

    // Frozen: the engine refuses an edit, a new line and a line's edit, and changes nothing.
    let edited = run(&mut e, &fiona, json!({ "object": invoice }), "edit", json!({ "name": "Changed" }), "inv-1-edit");
    assert_eq!(edited["error"], "frozen", "{edited}");
    assert!(edited["fix"].as_str().unwrap().contains("credit note") || edited["message"].as_str().unwrap().contains(&number), "{edited}");
    assert_eq!(run(&mut e, &fiona, json!({ "object": invoice }), "add_line", json!({ "name": "More", "quantity": 1, "unit": "flat", "unit_price": { "amount": 1, "currency": "EUR" } }), "inv-1-more")["error"], "frozen");
    assert_eq!(run(&mut e, &fiona, json!({ "object": invoice }), "finalize", json!({}), "inv-1-again")["error"], "frozen");
    let line = w.client().query_one("SELECT from_id FROM sepia.links WHERE link = 'invoice' AND to_id = $1 LIMIT 1", &[&invoice.split_once('/').unwrap().1]).unwrap().get::<_, String>(0);
    assert_eq!(run(&mut e, &fiona, json!({ "object": format!("LineItem/{line}") }), "edit", json!({ "quantity": 99 }), "line-edit")["error"], "frozen");
    let opened = e.call(&fiona, "open", &json!({ "object": invoice }));
    assert_eq!(opened["properties"]["name"], "Website inv-1");

    // A line says what it was finalized with. Once that invoice is raised above Clara, the line only says it's part of
    // something.
    let line = format!("LineItem/{line}");
    assert_eq!(e.call(&clara, "finalized", &json!({ "object": line }))["part_of"], invoice.as_str());
    let raise = |level: i32| w.client().execute("UPDATE objects.\"Invoice\" SET _level = $2 WHERE _id = $1", &[&invoice.split_once('/').unwrap().1, &level]).unwrap();
    let was: i32 = w.client().query_one("SELECT _level FROM objects.\"Invoice\" WHERE _id = $1", &[&invoice.split_once('/').unwrap().1]).unwrap().get(0);
    raise(2);
    let part = e.call(&clara, "finalized", &json!({ "object": line }));
    assert_eq!(part["frozen"], true, "{part}");
    assert_eq!(part["part_of"], json!({ "withheld": true }), "{part}");
    assert!(!part.to_string().contains(invoice.split_once('/').unwrap().1), "{part}");
    raise(was);

    // A correction still runs: a payment.
    done(run(&mut e, &fiona, json!({ "object": invoice }), "record_payment", json!({ "amount": { "amount": 1000, "currency": "EUR" }, "paid_on": "2026-12-14" }), "inv-1-pay"));

    // The next one finalized takes the next number; the one Clara was refused gave nothing back because it took none.
    let second = done(run(&mut e, &fiona, json!({ "object": other }), "finalize", json!({}), "inv-2-final"));
    assert_eq!(second["finalized"]["number"], format!("RE-{}-0002", year()), "{second}");

    // The accountant's export holds both, as they were frozen, for whoever may read their documents only.
    let from = format!("{}-01-01", year());
    let to = format!("{}-12-31", year());
    let export = e.call(&fiona, "document_export", &json!({ "export": "datev", "from": from, "to": to }));
    assert_eq!(export["count"], 2, "{export}");
    let text = export["text"].as_str().unwrap();
    assert!(text.starts_with("\"EXTF\";700;21"), "{text}");
    assert!(text.contains(&number), "{text}");
    let theirs = e.call(&clara, "document_export", &json!({ "export": "datev", "from": from, "to": to }));
    assert_eq!(theirs["count"], 0, "{theirs}");
    assert!(!theirs["text"].as_str().unwrap_or_default().contains(&number));

    // Every finalize is on the record, as the run that did it.
    assert!(w.count("SELECT count(*) FROM sepia.audit WHERE tool = 'run_action' AND args->>'action' = 'finalize'") >= 3);
}
