//! Saved work for readers who never open Sepia, on the unseen sample's model with rows written
//! by hand: a board exported as a PDF, its weekly digest to two people, the board embedded in another page, and a
//! dossier shared and exported. The guard's cases are all here: each reader gets only what they may read, nothing
//! hidden is counted, an export says whose view it is, and every read is on the record. Needs `docker compose up` in
//! `deploy/`.
//!
//! Nord and Elb are internal, and Main is a key account, which is confidential, and so are its invoices. Nord has a
//! confidential invoice too, 15, which a clerk at internal can't read. Ida is a finance manager at confidential, and
//! Dana a clerk at internal, both in finance.

use crate::store;
use postgres::{Client, NoTls};
use sepia_engine::tools::exports::{embed_for, embed_reader};
use sepia_engine::{Actor, Engine, actors, dashboards, mail, views};
use sepia_ontology::{Compiled, Inputs, compile_full};
use serde_json::{Value, json};

const DATA: &str = r#"
INSERT INTO sepia.model_versions (version, language, model) VALUES ('{version}', '0.1', '{}');
INSERT INTO sepia.syncs (version) VALUES ('{version}');
INSERT INTO objects."Customer" (_id, _source, _level, _first_sync, _last_change, customer_number, name, city, country, payment_terms_days, blocked, contact_email, segment) VALUES
    ('erp:1', 'erp', 1, 1, 1, '1', 'Nord Metall GmbH', 'Hamburg', 'DE', 30, false, 'ap@nord.example', 'industry'),
    ('erp:2', 'erp', 1, 1, 1, '2', 'Elb Handel KG', 'Hamburg', 'DE', 60, false, NULL, 'wholesale'),
    ('erp:3', 'erp', 2, 1, 1, '3', 'Main Logistik AG', 'Koeln', 'DE', 60, false, 'ap@main.example', 'key_accounts');
INSERT INTO objects."Invoice" (_id, _source, _level, _first_sync, _last_change, invoice_number, invoiced_on, due_date, amount__amount, amount__currency, paid__amount, paid__currency, currency, dunning_level, cancelled, paid_on) VALUES
    ('erp:11', 'erp', 1, 1, 1, '11', '2026-09-01', '2026-10-01', 100.00, 'EUR', 100.00, 'EUR', 'EUR', 0, false, '2026-10-11'),
    ('erp:12', 'erp', 1, 1, 1, '12', '2026-09-10', '2026-10-10', 100.00, 'EUR', 100.00, 'EUR', 'EUR', 0, false, '2026-10-10'),
    ('erp:15', 'erp', 2, 1, 1, '15', '2026-09-12', '2026-10-12', 900.00, 'EUR', 0.00, 'EUR', 'EUR', 0, false, NULL),
    ('erp:21', 'erp', 1, 1, 1, '21', '2026-09-01', '2026-10-31', 100.00, 'EUR', 100.00, 'EUR', 'EUR', 0, false, '2026-10-31'),
    ('erp:31', 'erp', 2, 1, 1, '31', '2026-09-01', '2026-10-31', 100.00, 'EUR', 100.00, 'EUR', 'EUR', 0, false, '2026-11-20'),
    ('erp:32', 'erp', 2, 1, 1, '32', '2026-06-01', '2026-07-31', 100.00, 'EUR', 100.00, 'EUR', 'EUR', 0, false, '2026-08-20');
INSERT INTO sepia.links (from_type, link, from_id, to_type, to_id) VALUES
    ('Invoice', 'customer', 'erp:11', 'Customer', 'erp:1'),
    ('Invoice', 'customer', 'erp:12', 'Customer', 'erp:1'),
    ('Invoice', 'customer', 'erp:15', 'Customer', 'erp:1'),
    ('Invoice', 'customer', 'erp:21', 'Customer', 'erp:2'),
    ('Invoice', 'customer', 'erp:31', 'Customer', 'erp:3'),
    ('Invoice', 'customer', 'erp:32', 'Customer', 'erp:3');
"#;

/// How many invoices each reader may count: all six for the manager, three for the clerk.
const ALL_INVOICES: i64 = 6;
const CLERKS_INVOICES: i64 = 3;

struct Fixture {
    compiled: Compiled,
    name: String,
    dsn: String,
}

impl Fixture {
    fn new() -> Self {
        let model = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../samples/unseen/model/ontology.yaml")).unwrap();
        let mail = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../samples/unseen/model/connectors/mail.yaml")).unwrap();
        let compiled = compile_full(&Inputs { ontology: model, bindings: None, connectors: vec![("mail".to_string(), mail)] })
            .unwrap_or_else(|outcome| panic!("unseen's model doesn't compile: {:#?}", outcome.errors));
        let (name, dsn) = store::seeded("exports", &compiled.ontology, &DATA.replace("{version}", &compiled.version));
        Self { compiled, name, dsn }
    }

    fn client(&self) -> Client {
        Client::connect(&self.dsn, NoTls).unwrap()
    }

    fn engine(&self) -> Engine<'_> {
        Engine::open(&self.compiled, &self.dsn).unwrap()
    }

    fn person(&self, e: &mut Engine<'_>, id: &str, level: &str) -> Actor {
        let token = actors::add(&mut self.client(), &self.compiled.ontology, id, "person", level, &["finance".to_string()], None).unwrap();
        e.authenticate(&token).unwrap()
    }

    /// How many lines of the audit log this actor has for this tool.
    fn audited(&self, actor: &str, tool: &str) -> Vec<(Value, Vec<String>, Vec<String>, Option<String>)> {
        self.client()
            .query("SELECT args, records, withheld, through FROM sepia.audit WHERE actor_id = $1 AND tool = $2 ORDER BY id", &[&actor, &tool])
            .unwrap()
            .iter()
            .map(|r| (r.get(0), r.get(1), r.get(2), r.get(3)))
            .collect()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        store::drop(&self.name);
    }
}

/// The manager's board, shared with the clerk: how many invoices there are, built only from the model so it runs at
/// each reader's clearance, the same broken down by customer, and invoices over 500, a condition she typed, which a
/// reader cleared for less than her doesn't get run at all.
fn board(e: &mut Engine<'_>, manager: &Actor) -> (i64, Vec<i64>) {
    let made = dashboards::create(e, manager, &json!({ "title": "Getting paid" }));
    let board = made["id"].as_i64().unwrap_or_else(|| panic!("{made}"));
    let widgets = [
        ("number", "How many invoices", json!({ "tool": "analysis", "args": { "measure": "Invoice.count", "period": "all" } })),
        ("bars", "Invoices by customer", json!({ "tool": "metric", "args": { "name": "Invoice.count", "group_by": "customer" } })),
        ("records", "Main's big invoices", json!({ "tool": "query", "args": { "type": "Invoice", "filter": "invoice_number == \"31\"" } })),
    ];
    let mut ids = Vec::new();
    for (kind, title, source) in widgets {
        let pinned = dashboards::pin(e, manager, &json!({ "dashboard": board, "title": title, "kind": kind, "source": source }));
        ids.push(pinned["pinned"].as_i64().unwrap_or_else(|| panic!("{kind}: {pinned}")));
    }
    let shared = e.call(manager, "share", &json!({ "board": board, "person": "dana" }));
    assert_eq!(shared["shares"][0]["person"], "dana", "{shared}");
    (board, ids)
}

/// How many invoices a board's export counts, from its analysis.
fn counted(export: &Value) -> i64 {
    export["charts"][0]["result"]["total"]["now"]["value"].as_f64().map(|n| n as i64).unwrap_or_else(|| panic!("no count: {export}"))
}

#[test]
fn a_boards_pdf_exported_by_someone_cleared_for_less_holds_nothing_above_them_says_whose_view_and_is_on_the_record() {
    let f = Fixture::new();
    let mut e = f.engine();
    let manager = f.person(&mut e, "ida", "confidential");
    let clerk = f.person(&mut e, "dana", "internal");
    let (board, ids) = board(&mut e, &manager);

    let hers = e.call(&manager, "export", &json!({ "board": board }));
    assert_eq!(hers["kind"], "board", "{hers}");
    assert_eq!(counted(&hers), ALL_INVOICES, "{hers}");
    assert_eq!(hers["view"]["by"], "ida");
    assert_eq!(hers["view"]["level"], "confidential");
    assert!(hers["charts"][2].get("withheld").is_none(), "{hers}");
    assert_eq!(hers["charts"][2]["result"]["total"], 1, "{hers}");

    // The clerk's PDF: her own count, the chart she isn't cleared for withheld with nothing of it, and her name on it.
    let theirs = e.call(&clerk, "export", &json!({ "board": board }));
    // The titles were written by someone cleared for more, so she gets ones made from what each reads.
    assert_eq!(theirs["title"], "Shared by ida", "{theirs}");
    assert_eq!(theirs["view"]["by"], "dana");
    assert_eq!(theirs["view"]["level"], "internal");
    assert_eq!(theirs["view"]["only_what_they_may_read"], true);
    assert_eq!(counted(&theirs), CLERKS_INVOICES, "{theirs}");
    let by_customer = theirs["charts"][1]["result"]["groups"].as_array().unwrap_or_else(|| panic!("{theirs}"));
    assert_eq!(by_customer.len(), 2, "only Nord and Elb: {theirs}");
    assert_eq!(by_customer.iter().filter_map(|g| g["value"].as_i64()).sum::<i64>(), CLERKS_INVOICES, "{theirs}");
    let withheld = &theirs["charts"][2];
    assert_eq!(withheld["withheld"], true, "{theirs}");
    assert_eq!(withheld["title"], dashboards::WITHHELD_TITLE);
    assert!(withheld.get("result").is_none() && withheld.get("source").is_none(), "{withheld}");
    let text = theirs.to_string();
    for hidden in ["Main Logistik", "erp:3\"", "erp:15", "erp:31", "erp:32", "invoice_number == ", "Main's big invoices", "Getting paid"] {
        assert!(!text.contains(hidden), "the clerk's export shows {hidden}: {text}");
    }

    // Both exports are on the record as each person's own, and hers says what was withheld from her.
    let lines = f.audited("dana", "export");
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert_eq!(lines[0].0["board"], board);
    assert!(lines[0].2.contains(&format!("widget/{}", ids[2])), "{lines:?}");
    assert_eq!(f.audited("ida", "export").len(), 1);

    // Someone the board isn't shared with gets nothing, said the same way as a board that isn't there.
    let stranger = f.person(&mut e, "eve", "restricted");
    assert_eq!(e.call(&stranger, "export", &json!({ "board": board }))["error"], "not_found");
    assert_eq!(e.call(&stranger, "export", &json!({ "board": 999_999 }))["error"], "not_found");
}

#[test]
fn the_same_digest_gives_two_recipients_at_different_clearances_their_own_numbers() {
    let f = Fixture::new();
    let mut e = f.engine();
    let manager = f.person(&mut e, "ida", "confidential");
    let clerk = f.person(&mut e, "dana", "internal");
    let (board, _) = board(&mut e, &manager);
    let stranger = f.person(&mut e, "eve", "internal");
    {
        let mut c = f.client();
        c.execute(
            "INSERT INTO sepia.settings (key, value) VALUES ('mail', $1)",
            // Invoices are for finance, and mail carries no compartments unless its setup names them.
            &[&json!({ "system": "mail", "app_url": "http://127.0.0.1:8787", "digest_hour": 0, "compartments": ["finance"] })],
        )
        .unwrap();
        for (person, address) in [("ida", "ida@firm.example"), ("dana", "dana@firm.example"), ("eve", "eve@firm.example")] {
            c.execute("INSERT INTO sepia.mail_people (person, address, digest, set_by) VALUES ($1, $2, false, $1)", &[&person, &address]).unwrap();
        }
    }

    // The manager sets it up for herself and for the clerk. Someone it isn't shared with can't be sent it, or get it.
    assert!(e.call(&manager, "digest", &json!({ "board": board })).get("error").is_none());
    let both = e.call(&manager, "digest", &json!({ "board": board, "person": "dana" }));
    assert_eq!(both["digests"].as_array().map(Vec::len), Some(2), "{both}");
    assert_eq!(e.call(&manager, "digest", &json!({ "board": board, "person": "eve" }))["error"], "not_shared");
    assert_eq!(e.call(&stranger, "digest", &json!({ "board": board }))["error"], "not_found");
    // The clerk sees only that she gets it, not who else does.
    let hers = e.call(&clerk, "digest", &json!({ "board": board }));
    assert_eq!(hers["digests"].as_array().map(Vec::len), Some(1), "{hers}");

    let round = mail::run_once(&mut e);
    assert_eq!(round["boards_queued"], 2, "{round}");
    let body = |person: &str| -> (String, i32) {
        let row = f
            .client()
            .query_one("SELECT body, level FROM sepia.mail_messages WHERE kind = 'board' AND person = $1 AND state = 'waiting'", &[&person])
            .unwrap_or_else(|e| panic!("no digest for {person}: {e}"));
        (row.get(0), row.get(1))
    };
    let (ida, ida_level) = body("ida");
    let (dana, dana_level) = body("dana");
    assert_eq!((ida_level, dana_level), (2, 1), "each is kept at the clearance it was read at");
    assert!(ida.contains(&format!("How many invoices: {ALL_INVOICES}")), "{ida}");
    assert!(ida.contains("Main Logistik AG: 2"), "{ida}");
    assert!(ida.contains("Main's big invoices: 1 records"), "{ida}");
    // The clerk's is worked out as her, though the manager set it up: her count, nothing above her, not even as a
    // count, and the chart she isn't cleared for named only as withheld.
    assert!(dana.contains(&format!(": {CLERKS_INVOICES}
")) && !dana.contains(&format!(": {ALL_INVOICES}
")), "{dana}");
    assert!(dana.contains("Nord Metall GmbH: 2"), "{dana}");
    assert!(dana.contains(&format!("{}: withheld", dashboards::WITHHELD_TITLE)), "{dana}");
    for hidden in ["Main", "erp:15", "invoice_number", "And 1 more", "Getting paid", "How many invoices"] {
        assert!(!dana.contains(hidden), "the clerk's digest shows {hidden}: {dana}");
    }
    assert!(dana.contains("at internal"), "{dana}");
    assert!(dana.contains("because ida set up"), "{dana}");

    // Each was read as its own person, through mail, and is on the record as theirs.
    let lines = f.audited("dana", "export");
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert_eq!(lines[0].3.as_deref(), Some("mail"));
    // A week's digest is queued once, and stopping hers stops it.
    assert_eq!(mail::run_once(&mut e)["boards_queued"], 0);
    let id = hers["digests"][0]["id"].as_i64().unwrap();
    assert!(e.call(&clerk, "digest", &json!({ "board": board, "remove": id })).get("error").is_none());
    assert_eq!(f.client().query_one("SELECT count(*) FROM sepia.digests WHERE person = 'dana'", &[]).unwrap().get::<_, i64>(0), 0);
}

#[test]
fn an_embed_read_by_a_viewer_cleared_for_less_or_by_no_one_signed_in_shows_nothing_above_them() {
    let f = Fixture::new();
    let mut e = f.engine();
    let manager = f.person(&mut e, "ida", "confidential");
    let clerk = f.person(&mut e, "dana", "internal");
    let (board, _) = board(&mut e, &manager);
    let other = dashboards::create(&mut e, &manager, &json!({ "title": "Another" }))["id"].as_i64().unwrap();

    // Only its owner embeds it, for a level no higher than her own.
    assert_eq!(e.call(&clerk, "embed", &json!({ "board": board }))["error"], "not_yours");
    assert_eq!(e.call(&manager, "embed", &json!({ "board": board, "level": "restricted" }))["error"], "above_you");
    let made = e.call(&manager, "embed", &json!({ "board": board, "level": "internal" }));
    let path = made["path"].as_str().unwrap_or_else(|| panic!("{made}")).to_string();
    let secret = path.trim_start_matches("/embed/");
    // The secret isn't on the record, nor kept: only its hash is.
    let audit: String = f.client().query_one("SELECT string_agg(args::text, ' ') FROM sepia.audit", &[]).unwrap().get(0);
    assert!(!audit.contains(secret), "{audit}");
    let (embed, embedded, level) = embed_for(&mut f.client(), &f.compiled.ontology, secret).expect("the secret opens the embed");
    assert_eq!((embedded, level), (board, 1));
    assert!(embed_for(&mut f.client(), &f.compiled.ontology, "00ff").is_none());

    // As the embed's route reads it: as whoever is signed in, or as the embed's own account.
    let through_embed = |e: &mut Engine<'_>, reader: &Actor, which: i64| -> Value {
        e.set_through(Some(&format!("embed:{embed}")));
        let read = e.call(reader, "export", &json!({ "board": which }));
        e.set_through(None);
        read
    };
    let nobody = embed_reader(embed, level, f.compiled.ontology.levels.len());
    assert_eq!(nobody.clearance.level, 1);
    assert!(nobody.clearance.compartments.is_empty());
    let anonymous = through_embed(&mut e, &nobody, board);
    assert!(anonymous.get("error").is_none(), "{anonymous}");
    assert_eq!(anonymous["view"]["by"], format!("embed:{embed}"));
    assert_eq!((anonymous["title"].as_str(), anonymous["owner"].is_null()), (Some("A board from Sepia"), true), "{anonymous}");
    // Invoices are for finance, and the embed has no compartments, so nobody signed in sees none of them.
    let text = anonymous.to_string();
    for hidden in ["Nord", "Elb", "Main", "erp:1", "erp:15", "invoice_number"] {
        assert!(!text.contains(hidden), "nobody signed in sees {hidden}: {text}");
    }
    assert!(anonymous["charts"][0]["result"]["total"]["now"]["value"].as_f64().is_none_or(|n| n == 0.0), "{anonymous}");

    // A clerk signed in where it's embedded reads it as herself, at internal: her own count, and no more.
    let hers = through_embed(&mut e, &clerk, board);
    assert_eq!(counted(&hers), CLERKS_INVOICES, "{hers}");
    assert_eq!(hers["view"]["by"], "dana");
    assert_eq!(hers["charts"][2]["withheld"], true, "{hers}");
    assert!(!hers.to_string().contains("Main"), "{hers}");
    // The manager signed in sees all of it.
    assert_eq!(counted(&through_embed(&mut e, &manager, board)), ALL_INVOICES);

    // The embed opens only its own board, and its account changes nothing.
    assert_eq!(through_embed(&mut e, &nobody, other)["error"], "not_found");
    assert_eq!(e.call(&nobody, "export", &json!({ "board": board }))["error"], "people_only");
    assert_eq!(e.call(&nobody, "keep", &json!({ "title": "x", "query": { "type": "Customer" } }))["error"], "reads_only");
    let lines = f.audited(&format!("embed:{embed}"), "export");
    assert!(lines.iter().any(|l| l.3.as_deref() == Some(&format!("embed:{embed}"))), "{lines:?}");

    // Once stopped, the secret opens nothing.
    assert!(e.call(&manager, "embed", &json!({ "board": board, "stop": embed })).get("error").is_none());
    assert!(embed_for(&mut f.client(), &f.compiled.ontology, secret).is_none());
    assert_eq!(through_embed(&mut e, &nobody, board)["error"], "not_found");
}

#[test]
fn an_embed_reads_no_higher_than_its_maker_now_and_stops_when_they_are_disabled() {
    let f = Fixture::new();
    let mut e = f.engine();
    let manager = f.person(&mut e, "ida", "confidential");
    f.person(&mut e, "dana", "internal");
    let (board, _) = board(&mut e, &manager);
    let made = e.call(&manager, "embed", &json!({ "board": board, "level": "internal" }));
    let secret = made["path"].as_str().unwrap_or_else(|| panic!("{made}")).trim_start_matches("/embed/").to_string();
    assert_eq!(embed_for(&mut f.client(), &f.compiled.ontology, &secret).map(|(_, _, level)| level), Some(1));

    // Ida is moved down to the lowest level: the embed now reads at hers, not at the one it was made for.
    f.client().execute("UPDATE sepia.actors SET level = $1 WHERE id = 'ida'", &[&f.compiled.ontology.levels[0]]).unwrap();
    let (embed, _, level) = embed_for(&mut f.client(), &f.compiled.ontology, &secret).expect("the embed still works");
    assert_eq!(level, 0);
    let nobody = embed_reader(embed, level, f.compiled.ontology.levels.len());
    assert_eq!(nobody.clearance.level, 0);

    // Moved back up, it never reads above the level it was made for.
    f.client().execute("UPDATE sepia.actors SET level = 'restricted' WHERE id = 'ida'", &[]).unwrap();
    assert_eq!(embed_for(&mut f.client(), &f.compiled.ontology, &secret).map(|(_, _, level)| level), Some(1));

    // Disabled, her embed opens nothing.
    f.client().execute("UPDATE sepia.actors SET disabled_at = now() WHERE id = 'ida'", &[]).unwrap();
    assert!(embed_for(&mut f.client(), &f.compiled.ontology, &secret).is_none());
}

#[test]
fn a_shared_dossier_read_by_someone_cleared_for_less_withholds_whats_above_them_and_its_pdf_says_whose_view() {
    let f = Fixture::new();
    let mut e = f.engine();
    let manager = f.person(&mut e, "ida", "confidential");
    let clerk = f.person(&mut e, "dana", "internal");

    let shared = e.call(&manager, "share", &json!({ "object": "Customer/erp:1", "person": "dana" }));
    assert_eq!(shared["shares"][0]["person"], "dana", "{shared}");
    assert!(e.call(&manager, "share", &json!({ "object": "Customer/erp:3", "person": "dana" })).get("error").is_none());
    // The clerk can't share what she can't read, and is told the same as for a record that isn't there.
    assert_eq!(e.call(&clerk, "share", &json!({ "object": "Customer/erp:3", "person": "ida" }))["error"], "not_found");

    // Shared with her: Nord, which she may read. Main, above her, isn't there and isn't counted.
    let lists = e.call(&clerk, "lists", &json!({}));
    let dossiers = lists["dossiers"].as_array().unwrap_or_else(|| panic!("{lists}"));
    assert_eq!(dossiers.len(), 1, "{lists}");
    assert_eq!(dossiers[0]["object"], "Customer/erp:1");
    assert_eq!(dossiers[0]["shared_by"], "ida");
    assert!(!lists.to_string().contains("erp:3"), "{lists}");

    // Its link is read again at her clearance: Nord's confidential invoice and its contact aren't there or counted.
    let hers = e.call(&manager, "export", &json!({ "object": "Customer/erp:1" }));
    let theirs = e.call(&clerk, "export", &json!({ "object": "Customer/erp:1" }));
    let invoices = |read: &Value| read["links"]["links"].as_array().and_then(|l| l.iter().find(|x| x["link"] == "invoices")).map(|x| x["count"].clone());
    assert_eq!(invoices(&hers), Some(json!(3)), "{hers}");
    assert_eq!(invoices(&theirs), Some(json!(2)), "{theirs}");
    assert_eq!(theirs["kind"], "dossier");
    assert_eq!(theirs["view"]["by"], "dana");
    assert_eq!(theirs["view"]["level"], "internal");
    let text = theirs.to_string();
    for hidden in ["erp:15", "ap@nord.example"] {
        assert!(!text.contains(hidden), "the clerk's dossier shows {hidden}: {text}");
    }
    assert!(hers.to_string().contains("erp:15"), "{hers}");
    // Main's dossier is refused her as if it weren't there.
    assert_eq!(e.call(&clerk, "export", &json!({ "object": "Customer/erp:3" }))["error"], "not_found");

    // The export is on the record as hers, naming the record.
    let lines = f.audited("dana", "export");
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert!(lines[0].1.contains(&"Customer/erp:1".to_string()), "{lines:?}");
    assert!(!lines[0].1.iter().any(|r| r.contains("erp:15")), "{lines:?}");
}

#[test]
fn sharing_renaming_arranging_and_deleting_a_board_and_saving_and_deleting_a_view_each_go_on_the_record() {
    let f = Fixture::new();
    let mut e = f.engine();
    let manager = f.person(&mut e, "ida", "confidential");
    let clerk = f.person(&mut e, "dana", "internal");
    let (board, ids) = board(&mut e, &manager);
    let which = board.to_string();

    assert!(dashboards::share(&mut e, &manager, &which, &json!({ "person": "dana", "can_edit": true })).get("error").is_none());
    assert!(dashboards::rename(&mut e, &manager, &which, &json!({ "title": "Paid on time" })).get("error").is_none());
    assert!(dashboards::arrange(&mut e, &manager, ids[0], &json!({ "move": 1 })).get("error").is_none());
    // The clerk may change the board, but not rename or delete it: refused, and on the record too.
    assert_eq!(dashboards::rename(&mut e, &clerk, &which, &json!({ "title": "Mine" }))["error"], "not_found");
    assert_eq!(dashboards::remove(&mut e, &clerk, &which)["error"], "not_found");
    assert!(dashboards::remove(&mut e, &manager, &which).get("error").is_none());

    let lines = |tool: &str| -> Vec<(String, String, Value)> {
        f.client()
            .query("SELECT actor_id, outcome, args FROM sepia.audit WHERE tool = $1 ORDER BY id", &[&tool])
            .unwrap()
            .iter()
            .map(|r| (r.get(0), r.get(1), r.get(2)))
            .collect()
    };
    let shared = lines("dashboards.share");
    assert_eq!((shared[0].0.as_str(), shared[0].1.as_str()), ("ida", "ok"), "{shared:?}");
    assert_eq!(shared[0].2["person"], "dana");
    assert_eq!(shared[0].2["board"], json!(which));
    let renamed = lines("dashboards.rename");
    assert_eq!(renamed.iter().map(|l| (l.0.as_str(), l.1.as_str())).collect::<Vec<_>>(), [("ida", "ok"), ("dana", "refused")], "{renamed:?}");
    let arranged = lines("dashboards.arrange");
    assert_eq!((arranged[0].0.as_str(), arranged[0].1.as_str(), &arranged[0].2["widget"]), ("ida", "ok", &json!(ids[0])), "{arranged:?}");
    let deleted = lines("dashboards.delete");
    assert_eq!(deleted.iter().map(|l| (l.0.as_str(), l.1.as_str())).collect::<Vec<_>>(), [("dana", "refused"), ("ida", "ok")], "{deleted:?}");
    // The `share` tool is one call, on the record once, as `share`.
    assert!(lines("dashboards.share").len() == 1 && !f.audited("ida", "share").is_empty());

    let saved = views::save(&mut e, &clerk, &json!({ "title": "Hamburg", "query": { "type": "Customer", "filter": "city == \"Hamburg\"" } }));
    let view = saved["id"].as_i64().unwrap_or_else(|| panic!("{saved}"));
    assert_eq!(views::save(&mut e, &clerk, &json!({ "title": "", "query": { "type": "Customer" } }))["error"], "bad_title");
    assert_eq!(views::remove(&mut e, &manager, view)["error"], "not_found");
    assert!(views::remove(&mut e, &clerk, view).get("error").is_none());
    let saves = lines("views.save");
    assert_eq!(saves.iter().map(|l| (l.0.as_str(), l.1.as_str())).collect::<Vec<_>>(), [("dana", "ok"), ("dana", "refused")], "{saves:?}");
    let removes = lines("views.remove");
    assert_eq!(removes.iter().map(|l| (l.0.as_str(), l.1.as_str())).collect::<Vec<_>>(), [("ida", "refused"), ("dana", "ok")], "{removes:?}");
    assert_eq!(removes[1].2["view"], view);
    // Each line holds who it was at the clearance they held, as a call's line does.
    let level: i32 = f.client().query_one("SELECT level FROM sepia.audit WHERE tool = 'views.remove' AND actor_id = 'dana'", &[]).unwrap().get(0);
    assert_eq!(level, 1);
}
