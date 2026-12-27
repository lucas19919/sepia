//! Links for people outside: billing's contracts sent for signing, and CRM's request form, on two
//! samples. The outbox worker sends each email to the fake mail server in `tests/fakes/mail.py`, and the test reads the
//! link and the code out of what it took, as the person outside would, and goes on as them: as the link's own actor,
//! which reads that one page and nothing else. Sepia keeps only hashes: no link or code is in the store or the audit log.
//!
//! Needs the containers from `docker compose up` in `deploy/`, and Python with the connectors' packages.
//!
//! Rosa manages Sepia, cleared for everything. Fiona is at confidential, which a contract's prices, and so its PDF,
//! need. Clara is at internal: she reads contracts but not their prices, so she may not send one for signing. Paul is at
//! public, and reads no contract.

use crate::apps::{CRM_CUSTOMERS, World, done, made, run};
use crate::mail::{http, python, repo, run_worker};
use sepia_engine::Engine;
use sepia_engine::actors::Actor;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};

/// The fake mail server, for the outbox to send to.
struct Mail {
    fake: Child,
    smtp: u64,
    control: u64,
}

impl Mail {
    fn start() -> Self {
        let python = python();
        let parts: Vec<&str> = python.split_whitespace().collect();
        let (program, prefix) = parts.split_first().unwrap();
        let mut fake = Command::new(program).args(prefix).arg(repo().join("tests/fakes/mail.py")).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().expect("python runs");
        let mut line = String::new();
        BufReader::new(fake.stdout.take().unwrap()).read_line(&mut line).unwrap();
        let ports: Value = serde_json::from_str(&line).unwrap_or_else(|_| panic!("the fake mail server didn't start: {line}"));
        Mail { fake, smtp: ports["smtp"].as_u64().unwrap(), control: ports["http"].as_u64().unwrap() }
    }

    fn login(&self) -> String {
        format!("smtp://sepia:mail-test-password@127.0.0.1:{}?security=none&from=office%40studio.example", self.smtp)
    }

    fn sent(&self) -> Vec<Value> {
        serde_json::from_str::<Value>(&http(self.control, "GET", "/_sent", "")).unwrap().as_array().unwrap().clone()
    }

    /// One round of the outbox worker, and what it says it did with the links' messages.
    fn outbox(&self, w: &World) -> Vec<Value> {
        let login = self.login();
        let round = run_worker("outbox", &w.live, &w.store, &["--once"], &[("SEPIA_SOURCE_MAIL_DSN", &login)]);
        round["outbox"]["public"].as_array().cloned().unwrap_or_default()
    }
}

impl Drop for Mail {
    fn drop(&mut self) {
        let _ = self.fake.kill();
        let _ = self.fake.wait();
    }
}

/// CRM, then billing, and the firm's mail system beside them, which a model gets as a profile in its connectors.
fn install(w: &World, crm_joins: Value, billing_joins: Value) {
    std::fs::copy(repo().join("samples/unseen/model/connectors/mail.yaml"), w.live.join("connectors/mail.yaml")).unwrap();
    let version = w.live_model().version;
    let mut client = w.client();
    client.execute("INSERT INTO sepia.model_versions (version, language, model) VALUES ($1, '0.1', '{}') ON CONFLICT DO NOTHING", &[&version]).unwrap();
    client.execute("INSERT INTO sepia.syncs (version) VALUES ($1)", &[&version]).unwrap();
    w.change(json!({ "install_app": "crm", "joins": crm_joins }));
    w.change(json!({ "install_app": "billing", "joins": billing_joins }));
}

/// The firm, and its mail, as a manager sets them in Settings.
fn set_up(e: &mut Engine<'_>, w: &World) {
    let rosa = w.person(e, "rosa");
    let firm = json!({
        "legal_name": "Studio Beispiel",
        "street": "Musterweg 5",
        "postcode": "10115",
        "city": "Berlin",
        "country": "DE",
        "tax_number": "12/345/67890",
        "vat_id": "DE123456789",
        "iban": "DE89 3704 0044 0532 0130 00",
        "bic": "COBADEFFXXX",
        "default_tax_rate": 19,
        "payment_days": 14,
    });
    let set = sepia_engine::settings::change(e, &rosa, &json!({ "do": "set_firm", "firm": firm }));
    assert!(set.get("error").is_none(), "{set}");
    let compartments: Vec<String> = e.compiled.ontology.compartments.clone();
    sepia_engine::mail::set_config(e, &json!({ "system": "mail", "app_url": "https://sepia.example", "compartments": compartments })).unwrap();
}

/// A finalized contract with a client, with two lines. `link` is what billing's Client link is called where it's
/// installed.
fn contract(e: &mut Engine<'_>, w: &World, (link, client): (&str, &str), key: &str) -> String {
    let fiona = w.person(e, "fiona");
    let made = made(&done(run(e, &fiona, json!({ "type": "Contract" }), "new", json!({ "name": format!("Retainer {key}"), link: client, "starts_on": "2027-01-01", "terms": "Monthly support." }), &format!("{key}-new"))));
    done(run(e, &fiona, json!({ "object": made }), "add_line", json!({ "name": "Support", "quantity": 12, "unit": "month", "unit_price": { "amount": 800, "currency": "EUR" } }), &format!("{key}-l1")));
    done(run(e, &fiona, json!({ "object": made }), "add_line", json!({ "name": "Setup", "quantity": 1, "unit": "flat", "unit_price": { "amount": 1500, "currency": "EUR" } }), &format!("{key}-l2")));
    done(run(e, &fiona, json!({ "object": made }), "finalize", json!({}), &format!("{key}-final")));
    made
}

/// The secret in a signing email, as the person it's for would click it.
fn secret_in(text: &str) -> String {
    let at = text.find("/sign/").unwrap_or_else(|| panic!("no link in {text}")) + "/sign/".len();
    text[at..at + 64].to_string()
}

/// The code in a code's email.
fn code_in(text: &str) -> String {
    text.lines().map(str::trim).find(|l| l.len() == 6 && l.bytes().all(|b| b.is_ascii_digit())).unwrap_or_else(|| panic!("no code in {text}")).to_string()
}

fn link_actor(w: &World, secret: &str) -> Actor {
    sepia_engine::public::link_reader(&mut w.client(), &w.live_model().ontology, secret).expect("the secret is a link's")
}

/// Every text the store keeps where a secret or a code could leak: the links and their messages, their events, and
/// the audit log.
fn store_text(w: &World) -> String {
    let mut client = w.client();
    let mut all = String::new();
    for sql in [
        "SELECT row_to_json(l)::text FROM sepia.public_links l",
        "SELECT row_to_json(m)::text FROM sepia.public_messages m",
        "SELECT row_to_json(e)::text FROM sepia.public_link_events e",
        "SELECT row_to_json(a)::text FROM sepia.audit a",
    ] {
        for row in client.query(sql, &[]).unwrap() {
            all.push_str(&row.get::<_, String>(0));
            all.push('\n');
        }
    }
    all
}

/// The last email the fake took for an address.
fn last_to(mail: &Mail, address: &str) -> Value {
    mail.sent().into_iter().rev().find(|m| m["to"].to_string().contains(address)).unwrap_or_else(|| panic!("nothing went to {address}"))
}

#[test]
fn on_maritime_a_contract_is_signed_through_its_link_which_opens_that_page_only_and_keeps_only_hashes() {
    std::env::set_current_dir(repo()).unwrap();
    let w = World::new("samples/maritime/model", "");
    install(&w, json!({}), json!({}));
    let live = w.live_model();
    let mut e = Engine::open(&live, &w.store).unwrap();
    e.worker = Some(w.worker());
    set_up(&mut e, &w);
    let mail = Mail::start();
    let (fiona, clara, paul) = (w.person(&mut e, "fiona"), w.person(&mut e, "clara"), w.person(&mut e, "paul"));
    let client = made(&done(run(&mut e, &fiona, json!({ "type": "Client" }), "new", json!({ "name": "Kunde GmbH", "email": "einkauf@kunde.example", "street": "Hauptstraße 1", "postcode": "80331", "city": "München" }), "client-1")));

    // A draft has nothing to sign.
    let draft = made(&done(run(&mut e, &fiona, json!({ "type": "Contract" }), "new", json!({ "name": "Draft", "client": client }), "draft-new")));
    assert_eq!(e.call(&fiona, "send_for_signing", &json!({ "object": draft }))["error"], "not_finalized");

    let signed = contract(&mut e, &w, ("client", &client), "c1");
    // Clara reads the contract but not its prices, which its link shows, so she may not send it, and is told why.
    let hers = e.call(&clara, "public_links", &json!({ "object": signed }));
    assert_eq!(hers["offers"][0]["can_send"], false, "{hers}");
    assert_eq!(e.call(&clara, "send_for_signing", &json!({ "object": signed }))["error"], "not_cleared");
    // Paul doesn't read it at all.
    assert_eq!(e.call(&paul, "send_for_signing", &json!({ "object": signed }))["error"], "not_found");
    assert_eq!(e.call(&paul, "public_links", &json!({ "object": signed }))["error"], "not_found");

    // Fiona may: the offer names who it goes to, from the frozen contract.
    let offer = e.call(&fiona, "public_links", &json!({ "object": signed }));
    assert_eq!(offer["offers"][0]["can_send"], true, "{offer}");
    assert_eq!(offer["offers"][0]["address"], "einkauf@kunde.example");
    assert_eq!(e.call(&fiona, "send_for_signing", &json!({ "object": signed, "days": 3 }))["error"], "bad_days");
    let sent = e.call(&fiona, "send_for_signing", &json!({ "object": signed, "days": 14, "message": "Wie besprochen. [[sepia:link]]" }));
    assert_eq!(sent["state"], "sending", "{sent}");
    assert_eq!(sent["address"], "e•••@kunde.example", "a list shows the address masked");
    assert_eq!(e.call(&fiona, "send_for_signing", &json!({ "object": signed }))["error"], "already_sent");

    // Nothing leaves before the outbox sends it, and then the link is made as it goes: only its hash is kept.
    assert!(mail.sent().is_empty());
    let round = mail.outbox(&w);
    assert_eq!(round[0]["state"], "sent", "{round:?}");
    let email = last_to(&mail, "einkauf@kunde.example");
    let text = email["text"].as_str().unwrap();
    assert!(email["subject"].as_str().unwrap().contains("Bitte unterschreiben"), "a German firm writes German: {email}");
    assert!(text.contains("https://sepia.example/sign/"), "{text}");
    assert!(!text.contains("[[sepia:"), "what the sender wrote can't carry a blank: {text}");
    let secret = secret_in(text);
    assert!(!store_text(&w).contains(&secret), "the link is nowhere in the store or the audit log");
    let listed = e.call(&fiona, "public_links", &json!({ "object": signed }));
    assert_eq!(listed["links"][0]["state"], "waiting", "{listed}");
    assert!(listed["links"][0]["opened_at"].is_null());

    // As the link: its page shows what billing's `shows` names, as frozen, and nothing else.
    let link = link_actor(&w, &secret);
    assert_eq!(link.kind, "public");
    let page = e.call(&link, "public_page", &json!({}));
    assert_eq!(page["state"], "waiting", "{page}");
    assert_eq!(page["firm"], "Studio Beispiel");
    let names: Vec<&str> = page["values"].as_array().unwrap().iter().map(|v| v["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["name", "number", "starts_on", "ends_on", "total"], "{page}");
    assert!(!page.to_string().contains("Monthly support"), "its terms aren't on the page, only in its PDF");
    assert!(!page.to_string().contains("einkauf@"), "the address is masked even to its signer");
    let pdf = e.call(&link, "public_document", &json!({}));
    assert!(pdf["content_base64"].as_str().is_some_and(|b| !b.is_empty()), "{pdf}");
    let opened = e.call(&fiona, "public_links", &json!({ "object": signed }));
    assert!(opened["links"][0]["opened_at"].is_string(), "Fiona sees it was opened: {opened}");

    // The link reads its own page and nothing else: no other tool, not even with another record named.
    for (tool, args) in [("open", json!({ "object": signed })), ("read", json!({ "type": "Contract" })), ("search", json!({ "query": "Kunde" })), ("public_links", json!({ "object": signed }))] {
        assert_eq!(e.call(&link, tool, &args)["error"], "unknown_tool", "{tool}");
    }
    let other = contract(&mut e, &w, ("client", &client), "c2");
    let asked = e.call(&link, "public_page", &json!({ "object": other }));
    assert_eq!(asked["values"], page["values"], "whatever it's asked, it reads its own record");
    // And nobody inside calls the outside's tools.
    for tool in ["public_page", "public_confirm", "public_sign", "public_request"] {
        assert_eq!(e.call(&fiona, tool, &json!({}))["error"], "unknown_tool", "{tool}");
    }

    // Signing needs the code first.
    assert_eq!(e.call(&link, "public_sign", &json!({ "name": "Karla Kunde", "agree": true }))["error"], "not_confirmed");
    assert_eq!(e.call(&link, "public_send_code", &json!({}))["code_asked"], true);
    assert_eq!(e.call(&link, "public_send_code", &json!({}))["error"], "wait", "one code a minute");
    mail.outbox(&w);
    let code = code_in(last_to(&mail, "einkauf@kunde.example")["text"].as_str().unwrap());
    let wrong = if code == "000000" { "111111" } else { "000000" };
    let missed = e.call(&link, "public_confirm", &json!({ "one_time_code": wrong }));
    assert_eq!((missed["state"].as_str(), missed["tries_left"].as_i64()), (Some("waiting"), Some(4)), "{missed}");
    assert_eq!(e.call(&link, "public_confirm", &json!({ "one_time_code": code }))["state"], "confirmed");
    assert!(!store_text(&w).contains(&format!("\"{code}\"")), "the code is nowhere in the store or the audit log");
    assert!(store_text(&w).contains("(a code, not kept here)"), "its call is on the log, without it");

    // Signed: the typed name, the record moved on by its own action, run as the link, and the signed PDF kept.
    assert_eq!(e.call(&link, "public_sign", &json!({ "name": "Karla Kunde" }))["error"], "not_agreed");
    assert_eq!(e.call(&link, "public_sign", &json!({ "name": " ", "agree": true }))["error"], "no_name");
    let done_ = e.call(&link, "public_sign", &json!({ "name": "  Karla   Kunde ", "agree": true }));
    assert_eq!(done_["state"], "signed", "{done_}");
    assert_eq!(done_["signed_name"], "Karla Kunde");
    let record = e.call(&fiona, "open", &json!({ "object": signed }));
    assert_eq!(record["properties"]["state"], "signed", "{record}");
    let id = signed.split_once('/').unwrap().1;
    assert_eq!(w.count(&format!("SELECT count(*) FROM sepia.runs WHERE actor_id LIKE 'link:%' AND action = 'mark_signed' AND object_id = '{id}'")), 1);
    let signed_pdf = e.call(&link, "public_document", &json!({}));
    let bytes = {
        use base64::Engine as _;
        base64::engine::general_purpose::STANDARD.decode(signed_pdf["content_base64"].as_str().unwrap()).unwrap()
    };
    assert!(bytes.starts_with(b"%PDF"), "{signed_pdf}");
    assert_eq!(e.call(&link, "public_sign", &json!({ "name": "Karla Kunde", "agree": true }))["error"], "not_found", "once is all");

    // The protocol, inside: who, when, the code's address, and the document's hashes only for someone who may read it.
    let theirs = e.call(&fiona, "public_links", &json!({ "object": signed }));
    let protocol = &theirs["links"][0]["protocol"];
    assert_eq!(protocol["name"]["untrusted_text"], "Karla Kunde", "what someone outside typed is marked as theirs: {theirs}");
    assert_eq!(protocol["right_first_time"], false, "one code was wrong first");
    assert!(protocol["document_sha256"].as_str().is_some_and(|h| h.len() == 64), "{protocol}");
    let events: Vec<&str> = theirs["links"][0]["events"].as_array().unwrap().iter().map(|e| e["event"].as_str().unwrap()).collect();
    assert_eq!(events, ["made", "sent", "opened", "code_sent", "wrong_code", "confirmed", "signed"], "{theirs}");
    let claras = e.call(&clara, "public_links", &json!({ "object": signed }));
    // Who signed and the code's address were read from the document, so they're withheld from her too.
    assert_eq!(claras["links"][0]["protocol"]["name"]["withheld"], true, "{claras}");
    assert_eq!(claras["links"][0]["signer_name"]["withheld"], true, "{claras}");
    assert!(!claras.to_string().contains("Karla") && !claras.to_string().contains("kunde.example"), "{claras}");
    assert!(claras["links"][0]["protocol"].get("document_sha256").is_none(), "Clara may not read the document: {claras}");
    // The signed copy is emailed with its PDF.
    mail.outbox(&w);
    let copy = last_to(&mail, "einkauf@kunde.example");
    assert!(copy["subject"].as_str().unwrap().starts_with("Unterschrieben"), "{copy}");
    assert!(!store_text(&w).contains(&secret));

    // Every outside call is on the record as the link, never as its secret.
    assert!(w.count("SELECT count(*) FROM sepia.audit WHERE actor_id LIKE 'link:%' AND tool = 'public_sign'") >= 1);

    // The second contract: a revoked link opens the same nothing as a mistyped one, which names nothing.
    let out = e.call(&fiona, "send_for_signing", &json!({ "object": other }));
    mail.outbox(&w);
    let second = secret_in(last_to(&mail, "einkauf@kunde.example")["text"].as_str().unwrap());
    let link2 = link_actor(&w, &second);
    assert_eq!(e.call(&link2, "public_page", &json!({}))["state"], "waiting");
    let revoked = e.call(&fiona, "revoke_public_link", &json!({ "link": out["id"], "why": "Wrong terms." }));
    assert_eq!(revoked["state"], "revoked", "{revoked}");
    let gone = e.call(&link2, "public_page", &json!({}));
    let not_a_link = e.call(&link2, "public_document", &json!({}));
    assert_eq!(gone["error"], "not_found");
    assert_eq!(gone["message"], not_a_link["message"], "{gone}");
    assert!(sepia_engine::public::link_reader(&mut w.client(), &w.live_model().ontology, &"a".repeat(64)).is_none(), "a mistyped secret is no link");
    assert!(!gone.to_string().contains("Retainer") && !gone.to_string().contains("revoked"), "it names nothing: {gone}");
}

#[test]
fn on_crm_five_wrong_codes_lock_a_link_and_the_request_form_makes_a_lead_marked_as_from_it() {
    std::env::set_current_dir(repo()).unwrap();
    let mut w = World::new("samples/crm", CRM_CUSTOMERS);
    // crm has an Invoice of its own, so billing's comes in as Bill, and CRM's Client takes Customer over.
    install(&w, json!({ "Client": { "take_over": "Customer" }, "Opportunity": { "as": "Deal" } }), json!({ "Invoice": { "as": "Bill" } }));
    let live = w.live_model();
    let mut e = Engine::open(&live, &w.store).unwrap();
    e.worker = Some(w.worker());
    set_up(&mut e, &w);
    let mail = Mail::start();
    let (rosa, fiona, clara) = (w.person(&mut e, "rosa"), w.person(&mut e, "fiona"), w.person(&mut e, "clara"));

    // Signing works here too, with the client renamed: its address comes from the customer it's with.
    let signed = contract(&mut e, &w, ("customer", "Customer/crm:001B"), "k1");
    let sent = e.call(&fiona, "send_for_signing", &json!({ "object": signed }));
    assert_eq!(sent["state"], "sending", "{sent}");
    mail.outbox(&w);
    let secret = secret_in(last_to(&mail, "pay@bolt.example")["text"].as_str().unwrap());
    let link = link_actor(&w, &secret);
    assert_eq!(e.call(&link, "public_page", &json!({}))["state"], "waiting");
    assert_eq!(e.call(&link, "public_send_code", &json!({}))["code_asked"], true);
    mail.outbox(&w);
    let code = code_in(last_to(&mail, "pay@bolt.example")["text"].as_str().unwrap());
    let wrong = if code == "999999" { "888888" } else { "999999" };

    // Five wrong tries lock it: the right code no longer works, and its sender sees it locked.
    for left in (1..5).rev() {
        assert_eq!(e.call(&link, "public_confirm", &json!({ "one_time_code": wrong }))["tries_left"], left);
    }
    assert_eq!(e.call(&link, "public_confirm", &json!({ "one_time_code": wrong }))["state"], "locked");
    assert_eq!(e.call(&link, "public_confirm", &json!({ "one_time_code": code }))["state"], "locked");
    assert_eq!(e.call(&link, "public_page", &json!({}))["state"], "locked");
    assert_eq!(e.call(&link, "public_send_code", &json!({}))["state"], "locked");
    let theirs = e.call(&fiona, "public_links", &json!({ "object": signed }));
    assert_eq!(theirs["links"][0]["state"], "locked", "{theirs}");
    assert_eq!(theirs["links"][0]["wrong_codes"], 5);
    assert_eq!(e.call(&fiona, "open", &json!({ "object": signed }))["properties"]["state"], "final", "nothing was signed");
    // A locked link frees the record for a new one.
    assert_eq!(e.call(&fiona, "send_for_signing", &json!({ "object": signed }))["state"], "sending");
    assert!(!store_text(&w).contains(&secret));

    // A link opens nothing while whoever sent it has no account or is cleared for less than it shows, and says so to
    // its sender's colleagues. It opens again if that's put right.
    mail.outbox(&w);
    let secret = secret_in(last_to(&mail, "pay@bolt.example")["text"].as_str().unwrap());
    let link = link_actor(&w, &secret);
    let gone = |w: &World| sepia_engine::public::link_reader(&mut w.client(), &w.live_model().ontology, &secret).is_none();
    let state = |e: &mut Engine<'_>| e.call(&rosa, "public_links", &json!({ "object": signed }))["links"].as_array().unwrap().iter().map(|l| l["state"].clone()).collect::<Vec<_>>();
    let out = state(&mut e);
    assert!(out.contains(&json!("waiting")) && !out.contains(&json!("stopped")), "{out:?}");
    let was: String = w.client().query_one("SELECT level FROM sepia.actors WHERE id = 'fiona'", &[]).unwrap().get(0);
    for lapse in ["disabled_at = now()".to_string(), format!("level = '{}'", live.ontology.levels[0])] {
        w.client().execute(&format!("UPDATE sepia.actors SET {lapse} WHERE id = 'fiona'"), &[]).unwrap();
        assert!(gone(&w), "a link outlived its sender: {lapse}");
        assert!(state(&mut e).contains(&json!("stopped")), "{lapse}");
        w.client().execute("UPDATE sepia.actors SET disabled_at = NULL, level = $1 WHERE id = 'fiona'", &[&was]).unwrap();
        assert!(!gone(&w), "{lapse}, put right");
    }
    assert_eq!(e.call(&link, "public_page", &json!({}))["state"], "waiting");

    // The request form: off until a manager turns it on, and only a manager sees it.
    assert_eq!(e.call(&clara, "public_forms", &json!({}))["error"], "not_allowed");
    let forms = e.call(&rosa, "public_forms", &json!({}));
    let form = &forms["forms"][0];
    assert_eq!((form["name"].as_str(), form["on"].as_bool(), form["action"].as_str()), (Some("quote"), Some(false), Some("Lead.new")), "{forms}");
    assert_eq!(e.call(&clara, "set_public_form", &json!({ "app": "crm", "name": "quote", "on": true }))["error"], "not_allowed");
    let on = e.call(&rosa, "set_public_form", &json!({ "app": "crm", "name": "quote", "on": true }));
    let address = on["forms"][0]["address"].as_str().unwrap_or_else(|| panic!("{on}")).to_string();
    let slug = address.trim_start_matches("/in/").to_string();
    let reader = sepia_engine::public::form_reader(&mut w.client(), &w.live_model().ontology, &slug).expect("the form is on");

    // As the form: its fields, and a request that makes a lead at once, marked as from the website, with only what it
    // asks for. What it made isn't said back.
    let page = e.call(&reader, "public_form", &json!({}));
    let params: Vec<&str> = page["fields"].as_array().unwrap().iter().map(|f| f["param"].as_str().unwrap()).collect();
    assert_eq!(params, ["name", "email", "company", "phone", "notes"], "{page}");
    assert_eq!(e.call(&reader, "public_request", &json!({ "values": { "email": "x@y.example" } }))["error"], "missing");
    let asked = e.call(&reader, "public_request", &json!({ "values": { "name": "Nora Neu", "email": "nora@neu.example", "notes": "A new website.", "stage": "converted", "owner": "nobody" } }));
    assert_eq!(asked["sent"], true, "{asked}");
    assert_eq!(asked.as_object().unwrap().len(), 2, "it says it was sent, and nothing about what it made: {asked}");
    let lead = w.client().query_one("SELECT source, stage, owner, notes FROM objects.\"Lead\" WHERE name = 'Nora Neu'", &[]).unwrap();
    let (source, stage, owner, notes): (Option<String>, Option<String>, Option<String>, Option<String>) = (lead.get(0), lead.get(1), lead.get(2), lead.get(3));
    assert_eq!(source.as_deref(), Some("website"));
    assert_eq!(stage.as_deref(), Some("new"), "what the form doesn't ask for can't be set");
    assert!(owner.is_none());
    assert_eq!(notes.as_deref(), Some("A new website."));
    assert_eq!(w.count("SELECT count(*) FROM sepia.runs WHERE actor_id LIKE 'form:%' AND action = 'new'"), 1);
    // The form reads nothing else either.
    assert_eq!(e.call(&reader, "open", &json!({ "object": "Customer/crm:001A" }))["error"], "unknown_tool");
    assert_eq!(e.call(&reader, "public_page", &json!({}))["error"], "not_found", "a form isn't a link");
    assert_eq!(e.call(&rosa, "public_forms", &json!({}))["forms"][0]["requests_this_month"], 1);

    // Whoever turned it on leaves, so it stops, and a manager sees why. Another turning it on keeps its address, so the
    // pages linking to it still work.
    let compartments: Vec<String> = rosa.clearance.compartments.iter().cloned().collect();
    w.add_person("mona", &live.ontology.levels[rosa.clearance.level], &compartments);
    w.client().execute("UPDATE sepia.actors SET role = (SELECT role FROM sepia.actors WHERE id = 'rosa') WHERE id = 'mona'", &[]).unwrap();
    let mona = w.person(&mut e, "mona");
    assert_eq!(e.call(&mona, "set_public_form", &json!({ "app": "crm", "name": "quote", "on": true }))["error"], "already_on");
    w.client().execute("UPDATE sepia.actors SET disabled_at = now() WHERE id = 'rosa'", &[]).unwrap();
    assert!(sepia_engine::public::form_reader(&mut w.client(), &w.live_model().ontology, &slug).is_none(), "a form outlived whoever turned it on");
    let stopped = e.call(&mona, "public_forms", &json!({}));
    assert_eq!((stopped["forms"][0]["on"].as_bool(), stopped["forms"][0]["stopped"].as_bool()), (Some(false), Some(true)), "{stopped}");
    let again = e.call(&mona, "set_public_form", &json!({ "app": "crm", "name": "quote", "on": true }));
    assert_eq!((again["forms"][0]["address"].as_str(), again["forms"][0]["on"].as_bool()), (Some(address.as_str()), Some(true)), "{again}");
    assert!(again["forms"][0].get("stopped").is_none(), "{again}");
    let reader = sepia_engine::public::form_reader(&mut w.client(), &w.live_model().ontology, &slug).expect("the form is on again");
    assert_eq!(e.call(&reader, "public_request", &json!({ "values": { "name": "Otto Ott", "email": "otto@ott.example" } }))["sent"], true);
    w.client().execute("UPDATE sepia.actors SET disabled_at = NULL WHERE id = 'rosa'", &[]).unwrap();

    // Off, its address opens nothing.
    e.call(&rosa, "set_public_form", &json!({ "app": "crm", "name": "quote", "on": false }));
    assert!(sepia_engine::public::form_reader(&mut w.client(), &w.live_model().ontology, &slug).is_none());
    assert_eq!(e.call(&reader, "public_request", &json!({ "values": { "name": "Late", "email": "l@l.example" } }))["error"], "not_found");
}
