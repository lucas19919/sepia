//! Erasing a person under the GDPR, keeping what GoBD retains: CRM and billing installed on two
//! samples, maritime as they are and crm with CRM's Client taking over its Customer. A person who was a lead, then a
//! client, with a contact, calls, a note, a file and a finalized invoice, asks to be forgotten. Rosa, cleared for
//! everything, previews and asks; she can't approve her own request, and Anna, also cleared for everything, approves
//! it. Afterwards the values are gone from the records, from every version of their history (so `as_of` reads them
//! blank), from search, notes and attachments, while the finalized invoice stays frozen with its PDF byte for byte, and
//! the audit log is as it was, with a certificate added. Once the invoice's retention ends, its erasure waits in
//! Decisions. Fiona, at confidential, and Clara, at internal, never see any of it, and are refused as for a record that
//! isn't there. Nothing here knows a business beyond the packs' names.
//!
//! Needs the containers from `docker compose up` in `deploy/`, and Python with the connectors' packages (Jinja2,
//! ReportLab, pypdf, lxml, Pillow).

use crate::apps::{CRM_CUSTOMERS, World, done, made, run};
use crate::mail::repo;
use sepia_engine::{Actor, Engine};
use serde_json::{Value, json};

/// What the person is called, which must be gone everywhere but the frozen invoice and the audit log afterwards.
const NAME: &str = "Becker";

fn firm() -> Value {
    json!({
        "legal_name": "Studio Beispiel", "street": "Musterweg 5", "postcode": "10115", "city": "Berlin", "country": "DE",
        "tax_number": "12/345/67890", "vat_id": "DE123456789", "iban": "DE89 3704 0044 0532 0130 00", "bic": "COBADEFFXXX",
        "default_tax_rate": 19, "payment_days": 14, "datev_consultant": "1234567", "datev_client": "12345",
    })
}

fn install(w: &World, crm_joins: Value, billing_joins: Value) {
    w.change(json!({ "install_app": "crm", "joins": crm_joins }));
    w.change(json!({ "install_app": "billing", "joins": billing_joins }));
}

/// A finalized invoice for the client, with one line, and its PDF's bytes as Fiona gets them.
fn finalized(e: &mut Engine<'_>, fiona: &Actor, invoice: &str, (link, client): (&str, &str)) -> (String, Value) {
    let made = made(&done(run(e, fiona, json!({ "type": invoice }), "new", json!({ "name": "Website relaunch", link: client }), "inv-new")));
    done(run(e, fiona, json!({ "object": made }), "add_line", json!({ "name": "Konzeption", "quantity": 4, "unit": "hour", "unit_price": { "amount": 95, "currency": "EUR" } }), "inv-l1"));
    let finalized = done(run(e, fiona, json!({ "object": made }), "finalize", json!({}), "inv-final"));
    let document = finalized["finalized"]["document"].clone();
    (made, document)
}

fn pdf(e: &mut Engine<'_>, who: &Actor, object: &str, document: &Value) -> String {
    let file = e.call(who, "attachment_file", &json!({ "object": object, "document": document }));
    file["content_base64"].as_str().unwrap_or_else(|| panic!("{file}")).to_string()
}

/// How many rows of each place a person's values could be hold the name. The audit log is left out: it's never
/// changed.
fn traces(w: &World, types: &[&str]) -> Vec<(String, i64)> {
    let mut places: Vec<(String, String)> = types.iter().map(|t| (format!("objects.{t}"), format!("SELECT count(*) FROM objects.\"{t}\" r WHERE to_jsonb(r)::text ILIKE '%{NAME}%'"))).collect();
    for (place, sql) in [
        ("history", "SELECT count(*) FROM sepia.history WHERE concat(old_value::text, new_value::text) ILIKE '%Becker%'"),
        ("runs", "SELECT count(*) FROM sepia.runs WHERE params::text ILIKE '%Becker%'"),
        ("notes", "SELECT count(*) FROM sepia.comments WHERE text ILIKE '%Becker%'"),
        ("other names", "SELECT count(*) FROM sepia.aliases WHERE name ILIKE '%Becker%'"),
        ("what documents say", "SELECT count(*) FROM sepia.facts WHERE concat(value::text, said) ILIKE '%Becker%'"),
        ("search", "SELECT count(*) FROM sepia.search WHERE concat(text, about) ILIKE '%Becker%'"),
        ("documents", "SELECT count(*) FROM sepia.documents WHERE filename ILIKE '%Becker%' OR title ILIKE '%Becker%'"),
        // The finalized invoice's PDF, and its passages, are kept by law.
        ("passages", "SELECT count(*) FROM sepia.document_chunks c WHERE text ILIKE '%Becker%' AND NOT EXISTS (SELECT 1 FROM sepia.frozen_records f WHERE f.document_id = c.document_id)"),
    ] {
        places.push((place.to_string(), sql.to_string()));
    }
    places.into_iter().map(|(place, sql)| (place, w.count(&sql))).collect()
}

/// Builds the search entries of every record of `types`, as the worker's tick would, with no embedding.
fn index(w: &World, live: &sepia_ontology::Compiled, types: &[&str]) {
    let checker = sepia_ontology::check::Checker::new(&live.ontology, live.bindings.as_ref(), &live.profiles);
    checker.run();
    let mut client = w.client();
    let mut records = Vec::new();
    for ty in types {
        for row in client.query(&format!("SELECT _id::text FROM objects.\"{ty}\""), &[]).unwrap() {
            records.push((ty.to_string(), row.get::<_, String>(0)));
        }
    }
    let mut txn = client.transaction().unwrap();
    sepia_search::index::refresh_records(&mut txn, live, &checker, &records).unwrap();
    txn.commit().unwrap();
}

fn now(w: &World) -> String {
    std::thread::sleep(std::time::Duration::from_millis(1100));
    let at: String = w.client().query_one("SELECT to_char(now() AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"')", &[]).unwrap().get(0);
    std::thread::sleep(std::time::Duration::from_millis(1100));
    at
}

fn value<'v>(read: &'v Value, name: &str) -> &'v Value {
    read["values"]["values"].as_array().unwrap().iter().find(|v| v["name"] == name).unwrap_or_else(|| panic!("no {name} in {read}"))
}

/// Fiona and Clara, below the highest clearance, are refused every erasure tool in the words a missing record gets,
/// and have no erasure in Decisions.
fn refused_below(e: &mut Engine<'_>, w: &World, object: &str, request: Option<i64>) {
    let missing = object.split_once('/').map(|(t, _)| format!("{t}/nothing-here")).unwrap();
    for who in ["fiona", "clara"] {
        let actor = w.person(e, who);
        let calls = [
            ("erasure_preview", json!({ "object": object }), json!({ "object": missing })),
            ("erasure", json!({ "object": object }), json!({ "object": missing })),
            ("start_erasure", json!({ "object": object, "asked_on": "2026-12-01", "asked_how": "email" }), json!({ "object": missing, "asked_on": "2026-12-01", "asked_how": "email" })),
            ("decide_erasure", json!({ "id": request.unwrap_or(1), "decision": "approve" }), json!({ "id": 999_999, "decision": "approve" })),
        ];
        for (tool, there, not_there) in calls {
            let (a, b) = (e.call(&actor, tool, &there), e.call(&actor, tool, &not_there));
            assert_eq!(a["error"], "not_found", "{who} {tool}: {a}");
            assert_eq!((&a["error"], &a["message"], &a["fix"]), (&b["error"], &b["message"], &b["fix"]), "{who} {tool} tells a hidden record from a missing one");
        }
        let queue = e.call(&actor, "decisions", &json!({}));
        assert!(queue.get("error").is_none(), "{queue}");
        assert!(queue["kinds"]["erasure"].as_i64().unwrap_or(0) == 0 && !queue.to_string().contains("\"erasure\":{"), "{who} sees an erasure in Decisions: {queue}");
    }
}

/// The whole flow on one sample. `client` is the record that is the person; `types` the types their values could be in.
#[allow(clippy::too_many_arguments)]
fn erase(w: &mut World, invoice_type: &str, invoice_link: &str, client: Option<&str>, types: &[&str]) {
    let all = w.live_model().ontology.compartments.clone();
    w.add_person("anna", "restricted", &all);
    let live = w.live_model();
    let mut e = Engine::open(&live, &w.store).unwrap();
    e.worker = Some(w.worker());
    let (rosa, anna, fiona) = (w.person(&mut e, "rosa"), w.person(&mut e, "anna"), w.person(&mut e, "fiona"));
    let set = sepia_engine::settings::change(&mut e, &rosa, &json!({ "do": "set_firm", "firm": firm() }));
    assert!(set.get("error").is_none(), "{set}");

    // Jana Becker was a lead, then a client, with a call, a contact, a note, a file and a finalized invoice. On crm, she
    // is one of crm's own customers, taken over by CRM's Client, so no lead leads to her.
    let (client, lead) = match client {
        Some(customer) => {
            done(run(&mut e, &fiona, json!({ "object": customer }), "edit", json!({ "name": "Becker Design", "email": "jana@becker-design.example", "street": "Westendstraße 112" }), "client-edit"));
            (customer.to_string(), None)
        }
        None => {
            let lead = made(&done(run(&mut e, &fiona, json!({ "type": "Lead" }), "new", json!({ "name": "Jana Becker", "company": "Becker Design", "email": "jana@becker-design.example", "phone": "+49 89 2154 0731", "notes": "Becker prefers calls after 4 pm." }), "lead")));
            done(run(&mut e, &fiona, json!({ "object": lead }), "log_call", json!({ "outcome": "reached", "note": "Spoke to Jana Becker about packaging." }), "call"));
            let client = made(&done(run(&mut e, &fiona, json!({ "object": lead }), "make_client", json!({}), "convert")));
            done(run(&mut e, &fiona, json!({ "object": client }), "edit", json!({ "street": "Westendstraße 112", "postcode": "80339", "city": "München" }), "client-edit"));
            (client, Some(lead))
        }
    };
    let contact = made(&done(run(&mut e, &fiona, json!({ "type": "Contact" }), "new", json!({ "name": "Jana Becker", "email": "jana@becker-design.example", invoice_link: client }), "contact")));
    let noted = e.call(&fiona, "comment", &json!({ "object": client, "text": "Becker wants the invoice by post." }));
    assert!(noted.get("error").is_none(), "{noted}");
    use base64::Engine as _;
    let file = base64::engine::general_purpose::STANDARD.encode(b"Briefing for Jana Becker: packaging for small brands.");
    let attached = e.call(&fiona, "attach", &json!({ "object": client, "name": "Briefing_Becker.txt", "content_base64": file, "mime_type": "text/plain" }));
    assert!(attached.get("error").is_none(), "{attached}");
    let (invoice, document) = finalized(&mut e, &fiona, invoice_type, (invoice_link, &client));
    let before_pdf = pdf(&mut e, &fiona, &invoice, &document);
    let frozen = |w: &World| -> (String, String) {
        let row = w.client().query_one("SELECT to_jsonb(f)::text, (SELECT encode(sha256(bytes), 'hex') FROM sepia.attachment_files a WHERE a.document_id = f.document_id) FROM sepia.frozen_records f WHERE f.object_id = $1", &[&invoice.split_once('/').unwrap().1]).unwrap();
        (row.get(0), row.get::<_, Option<String>>(1).unwrap_or_default())
    };
    let frozen_before = frozen(w);
    let named = e.call(&fiona, "set_other_name", &json!({ "object": client, "name": "Becker Grafik" }));
    assert!(named.get("error").is_none(), "{named}");
    let (ty, id) = client.split_once('/').unwrap();
    w.client()
        .execute(
            "INSERT INTO sepia.facts (document_id, object_type, object_id, label, value, said, stands) SELECT document_id, $1, $2, 'Contact', '\"Jana Becker\"', 'Contact: Jana Becker', 'new'
             FROM sepia.document_links WHERE object_type = $1 AND object_id = $2 LIMIT 1",
            &[&ty, &id],
        )
        .unwrap();
    let mut indexed = types.to_vec();
    indexed.push(invoice_type);
    index(w, &live, &indexed);
    let search: i64 = w.count("SELECT count(*) FROM sepia.search");
    assert!(search > 0);
    let then = now(w);
    let audit_lines = w.count("SELECT count(*) FROM sepia.audit WHERE args::text ILIKE '%Becker%' AND tool <> 'search'");
    assert!(audit_lines > 0);
    let before = traces(w, types);
    for (place, n) in &before[..types.len()] {
        assert!(*n > 0, "the name isn't in {place} to begin with");
    }

    // Below the highest clearance, nothing about erasing is there.
    refused_below(&mut e, w, &client, None);

    // Rosa sees all it touches: the four kinds of record blanked, the note, file and search entries deleted, and the
    // invoice kept by law until the end of the eighth year after it was finalized.
    let preview = e.call(&rosa, "erasure_preview", &json!({ "object": client }));
    assert!(preview.get("error").is_none(), "{preview}");
    let blanked: Vec<&str> = preview["blank"].as_array().unwrap().iter().map(|b| b["type"].as_str().unwrap()).collect();
    for ty in types {
        assert!(blanked.contains(ty), "{ty} isn't blanked: {preview}");
    }
    assert!(preview["blank_total"]["versions"].as_i64().unwrap() > 0, "{preview}");
    assert_eq!(preview["delete"]["notes"], 1, "{preview}");
    assert_eq!(preview["delete"]["attachments"].as_array().unwrap().len(), 1, "{preview}");
    assert!(preview["delete"]["search_entries"].as_i64().unwrap() > 0, "{preview}");
    let year: i32 = w.client().query_one("SELECT extract(year FROM current_date)::int", &[]).unwrap().get(0);
    assert_eq!(preview["kept"].as_array().unwrap().len(), 1, "{preview}");
    assert_eq!(preview["kept"][0]["object"], invoice.as_str());
    assert_eq!(preview["kept"][0]["until"], format!("{}-12-31", year + 8), "{preview}");
    // Nothing changed by looking.
    assert_eq!(traces(w, types), before);

    // Rosa asks, and can't approve her own request; it isn't in her Decisions, and it is in Anna's.
    let asked = e.call(&rosa, "start_erasure", &json!({ "object": client, "asked_on": "2026-12-14", "asked_how": "email" }));
    assert_eq!(asked["state"], "asked", "{asked}");
    let id = asked["id"].as_i64().unwrap();
    assert_eq!(e.call(&rosa, "start_erasure", &json!({ "object": client, "asked_on": "2026-12-14", "asked_how": "email" }))["error"], "already_asked");
    let own = e.call(&rosa, "decide_erasure", &json!({ "id": id, "decision": "approve" }));
    assert_eq!(own["error"], "asked_it", "{own}");
    let mine = e.call(&rosa, "erasure", &json!({ "object": client }));
    assert_eq!((mine["requests"][0]["you_can_decide"].clone(), mine["requests"][0]["why_not"].clone()), (json!(false), json!("asked_it")), "{mine}");
    assert_eq!(e.call(&rosa, "decisions", &json!({ "kind": "erasure" }))["choices"], json!([]));
    let theirs = e.call(&anna, "decisions", &json!({ "kind": "erasure" }));
    assert_eq!(theirs["choices"][0]["opens"]["erasure"], id, "{theirs}");
    assert_eq!(theirs["choices"][0]["due_at"], "2027-01-14", "the law gives a month: {theirs}");
    assert_eq!(traces(w, types), before, "asking erased something");
    refused_below(&mut e, w, &client, Some(id));

    // Anna approves, and it runs in one transaction, with a certificate on the audit log.
    let approved = e.call(&anna, "decide_erasure", &json!({ "id": id, "decision": "approve" }));
    assert_eq!(approved["state"], "done", "{approved}");
    let certificate = &approved["certificate"];
    assert!(certificate["blanked"]["records"].as_i64().unwrap() >= types.len() as i64, "{certificate}");
    assert_eq!(certificate["deleted"]["notes"], 1);
    assert_eq!(certificate["deleted"]["attachments"], 1);
    assert_eq!(certificate["kept"][0]["object"], invoice.as_str());
    let line: Value = w.client().query_one("SELECT to_jsonb(a) FROM sepia.audit a WHERE id = $1 AND tool = 'erasure_certificate' AND actor_id = 'anna'", &[&certificate["audit_id"].as_i64().unwrap()]).unwrap().get(0);
    assert!(line.to_string().contains(&contact), "the certificate addresses what it erased: {line}");
    assert!(!line.to_string().contains(NAME) && !line.to_string().contains("jana@"), "the certificate holds a value: {line}");
    assert_eq!(e.call(&anna, "decide_erasure", &json!({ "id": id, "decision": "approve" }))["error"], "already_decided");

    // The values are gone from the records, every version of their history, the runs that wrote them, notes, files
    // and search.
    for (place, n) in traces(w, types) {
        assert_eq!(n, 0, "{NAME} is still in {place}");
    }
    for object in [Some(&client), lead.as_ref(), Some(&contact)].into_iter().flatten() {
        let read = e.call(&fiona, "read", &json!({ "object": object }));
        assert_eq!(value(&read, "name")["erased"], true, "{read}");
        assert!(value(&read, "name")["value"].is_null(), "{read}");
        assert!(read["identity"]["erased"]["at"].is_string(), "{read}");
        // As of before the erasure too.
        let past = e.call(&fiona, "read", &json!({ "object": object, "as_of": then }));
        assert!(past.get("error").is_none(), "{past}");
        assert!(value(&past, "name")["value"].is_null() && value(&past, "name")["erased"] == true, "{past}");
        assert!(!past.to_string().contains(NAME), "{past}");
    }
    let found = e.call(&rosa, "search", &json!({ "query": "Becker" }));
    assert!(!found.to_string().contains(&client) && !found.to_string().contains(&contact), "{found}");
    assert_eq!(e.call(&rosa, "attachments", &json!({ "object": client }))["total"], 0);
    // The frozen invoice is kept as it was, byte for byte, still issued to her name.
    assert_eq!(frozen(w), frozen_before);
    assert_eq!(pdf(&mut e, &fiona, &invoice, &document), before_pdf);
    assert!(frozen_before.0.contains(NAME), "the frozen invoice doesn't name who it was issued to: {}", frozen_before.0);
    let refrozen = run(&mut e, &fiona, json!({ "object": invoice }), "edit", json!({ "name": "Changed" }), "inv-edit");
    assert_eq!(refrozen["error"], "frozen", "{refrozen}");
    // The audit log is as it was, with the certificate on its end.
    assert_eq!(w.count("SELECT count(*) FROM sepia.audit WHERE args::text ILIKE '%Becker%' AND tool <> 'search'"), audit_lines);
    assert_eq!(w.count("SELECT count(*) FROM sepia.audit WHERE tool = 'erasure_certificate'"), 1);
    let done_view = e.call(&rosa, "erasure", &json!({ "object": client }));
    assert_eq!(done_view["requests"][0]["state"], "done", "{done_view}");
    assert_eq!(done_view["requests"][0]["certificate"]["audit_id"], certificate["audit_id"]);

    // When the invoice's retention ends, its erasure waits in Decisions, for anyone cleared for everything.
    assert_eq!(e.call(&rosa, "decisions", &json!({ "kind": "erasure" }))["choices"], json!([]));
    w.client().execute("UPDATE sepia.erasure_requests SET kept_until = current_date - 1 WHERE id = $1", &[&id]).unwrap();
    let due = e.call(&rosa, "decisions", &json!({ "kind": "erasure" }));
    assert_eq!(due["choices"][0]["phase"], "kept", "{due}");
    refused_below(&mut e, w, &client, Some(id));
    let declined = e.call(&rosa, "decide_erasure", &json!({ "id": id, "decision": "decline" }));
    assert_eq!(declined["error"], "keep_or_erase", "{declined}");
    let gone = e.call(&rosa, "decide_erasure", &json!({ "id": id, "decision": "approve" }));
    assert_eq!(gone["kept_erased"], true, "{gone}");
    assert_eq!(w.count(&format!("SELECT count(*) FROM sepia.frozen_records WHERE object_id = '{}' AND snapshot IS NULL AND document_id IS NULL", invoice.split_once('/').unwrap().1)), 1);
    assert_eq!(w.count("SELECT count(*) FROM sepia.frozen_records WHERE snapshot::text ILIKE '%Becker%'"), 0);
    assert_eq!(w.count("SELECT count(*) FROM sepia.document_chunks WHERE text ILIKE '%Becker%'"), 0, "the invoice's passages outlived it");
    let file = e.call(&fiona, "attachment_file", &json!({ "object": invoice, "document": document }));
    assert_eq!(file["error"], "not_found", "{file}");
    assert_eq!(e.call(&rosa, "decisions", &json!({ "kind": "erasure" }))["choices"], json!([]));
    assert_eq!(w.count("SELECT count(*) FROM sepia.audit WHERE tool = 'erasure_certificate'"), 2);
}

#[test]
fn on_maritime_erasing_a_client_blanks_their_values_everywhere_and_keeps_the_frozen_invoice() {
    std::env::set_current_dir(repo()).unwrap();
    let mut w = World::new("samples/maritime/model", "");
    install(&w, json!({}), json!({}));
    erase(&mut w, "Invoice", "client", None, &["Client", "Lead", "Contact", "Interaction"]);
}

#[test]
fn on_crm_erasing_a_customer_crm_took_over_blanks_their_values_and_keeps_the_frozen_bill() {
    std::env::set_current_dir(repo()).unwrap();
    let mut w = World::new("samples/crm", CRM_CUSTOMERS);
    install(&w, json!({ "Client": { "take_over": "Customer" }, "Opportunity": { "as": "Deal" } }), json!({ "Invoice": { "as": "Bill" } }));
    let live = w.live_model();
    // crm's own Customer says its name, email and phone are personal, and CRM's street stays personal in it.
    let customer = &live.ontology.object_types["Customer"];
    for name in ["name", "email", "phone", "street"] {
        assert!(customer.properties[name].personal, "Customer.{name} isn't personal");
    }
    assert!(!customer.properties["country"].personal);
    erase(&mut w, "Bill", "customer", Some("Customer/crm:001A"), &["Customer", "Contact"]);
}
