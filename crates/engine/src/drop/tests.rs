use super::*;
use serde_json::json;
use crate::import::Reading;
use crate::sheets::{Cell, Table};
use std::collections::{BTreeMap, BTreeSet};

#[test]
fn a_type_is_named_from_what_was_typed_or_the_files_name() {
    assert_eq!(pascal("open lead"), "OpenLead");
    assert_eq!(pascal("SalesLead"), "SalesLead");
    assert_eq!(pascal("  Kunden-Übersicht "), "KundenUebersicht");
    assert_eq!(type_name("kiln batches.csv"), "KilnBatch");
    assert_eq!(type_name("leads.xlsx"), "Lead");
    assert_eq!(type_name("addresses.csv"), "Address");
    assert_eq!(field_name("E-Mail"), "e_mail");
    // Dates, numbers, a copy's mark and an export's words say nothing of what a file holds.
    assert_eq!(type_name("leads_2026-12-21.csv"), "Lead");
    assert_eq!(type_name("Orders export (3).xlsx"), "Order");
    assert_eq!(type_name("kilnmj3k batches.csv"), "Kilnmj3kBatch", "a word with letters in it stays, numbers and all");
    assert_eq!(type_name("Kunden.xlsx"), "Customer", "a German word the lists know is the model's English one");
    assert_eq!(type_name("Kundenliste_final.xlsx"), "Customer");
    assert_eq!(type_name("2026-12-21.csv"), "Record");
    // A name a type has already is the type the file brings in, never a number while a word will do.
    assert_eq!(free_name("Order", |t| t == "Order"), "ImportedOrder");
    assert_eq!(free_name("Order", |t| t == "Order" || t == "ImportedOrder"), "ImportedOrder2");
    assert_eq!(free_name("Lead", |_| false), "Lead");
    assert_eq!(called("leads_2026-12-21.csv"), "Leads");
    assert_eq!(called("Orders export (3).xlsx"), "Orders");
}

#[test]
fn names_are_ascii_and_people_read_the_words_they_wrote() {
    for (header, name) in [("Teléfono", "telefono"), ("Société", "societe"), ("Дата создания", "data_sozdaniya"), ("Größe", "groesse"), ("Şehir", "sehir"), ("Τηλέφωνο", "tilefono")] {
        assert_eq!(field_name(header), name);
    }
    // Chinese has no spelling, so its name is a neutral one, always the same for the same words.
    let company = field_name("公司");
    assert!(company.starts_with("field_") && company.is_ascii() && company == field_name("公司 ") && company != field_name("电话"), "{company}");
    assert_eq!(field_name("型号 A"), field_name("型号 a"), "never only the part that's in Latin letters");
    assert_ne!(field_name("型号 A"), "a");
    assert_eq!(label_of(&company, &["Firm".into(), "公司".into()]), Some("公司"));
    assert_eq!(label_of("telefono", &["Teléfono".into()]), Some("Teléfono"));
    assert_eq!(label_of("telefono_2", &["Teléfono".into()]), Some("Teléfono"));
    assert_eq!(label_of("phone", &["Teléfono".into()]), None, "another word for it isn't what it's called");
    assert_eq!(pascal("客户").len(), "Record".len() + 6);
    assert_eq!(pascal("Клиенты"), "Klienty");
    assert_eq!(pascal("Señal de tráfico"), "SenalDeTrafico");
    assert_eq!(type_label("Klienty", &["Клиенты".into()]), Some("Клиенты"));
    assert_eq!(type_label("SalesOrder", &["sales-order".into()]), None);
    assert_eq!((called("клиенты_2026.csv"), type_name("клиенты_2026.csv")), ("Клиенты".to_string(), "Klienty".to_string()));
    assert_eq!((called("客户.xlsx"), type_name("客户.xlsx")), ("客户".to_string(), pascal("客户")));
    let values = [value_name("Новый"), value_name("进行中"), value_name("Open")];
    let meaning = format!("The job's state. Its values: Новый ({}), 进行中 ({}).", values[0], values[1]);
    assert_eq!(value_labels(&meaning, &values), BTreeMap::from([(values[0].clone(), "Новый".to_string()), (values[1].clone(), "进行中".to_string())]));
}

#[test]
fn long_numbers_phones_and_codes_are_text_and_counts_are_numbers() {
    let cell = |t: &str| Cell::Text(t.to_string());
    let kind = |name: &str, texts: &[&str]| {
        let cells: Vec<Cell> = texts.iter().map(|t| cell(t)).collect();
        kind_of(name, &cells.iter().collect::<Vec<_>>(), Reading::default())
    };
    assert_eq!(kind("Teléfono", &["+34600111222", "+34600111223"]), "string");
    assert_eq!(kind("Column 3", &["+34600111222", "+34600111223"]), "string");
    assert_eq!(kind("Телефон", &["79161234567", "79161234568"]), "string");
    assert_eq!(kind("Reference", &["12345678901234567890", "12345678901234567891"]), "string");
    assert_eq!(kind("Order number", &["1001", "1002"]), "string");
    assert_eq!(kind("Bestellnummer", &["1001", "1002"]), "string");
    assert_eq!(kind("Количество", &["10", "12"]), "integer");
    assert_eq!(kind("Employees", &["10", "12"]), "integer");
    assert_eq!(kind("When", &["11/03/2026", "11/14/2026"]), "date");
    assert_eq!(kind("Дата", &["3 ноября 2026", "14.11.2026"]), "date");
    assert_eq!(kind("状态", &["进行中", "完成", "进行中", "完成"]), "enum");
    // What stands for nothing doesn't change what a column is.
    let (_, columns) = read("a.csv", "Name,Amount,Joined\nAnn,10,2026-11-01\nBo,NA,-\nNull,N/A,0000-00-00\n");
    assert_eq!(columns.iter().map(|c| (c.kind.as_str(), c.filled)).collect::<Vec<_>>(), [("string", 3), ("integer", 2), ("date", 1)]);
}

#[test]
fn a_leads_file_in_each_language_the_lists_know_goes_into_lead_by_its_columns() {
    let compiled = with_crm();
    for (file, header) in [
        ("clientes potenciales.csv", "Nombre completo;Empresa;Correo electrónico;Teléfono;Origen;Observaciones"),
        ("prospects.csv", "Nom complet;Société;Courriel;Téléphone;Provenance;Commentaires"),
        ("export.csv", "Nome e cognome;Ragione sociale;Indirizzo e-mail;Cellulare;Fonte;Osservazioni"),
        ("export.csv", "Nome completo;Razão social;Endereço de e-mail;Telemóvel;Origem;Observações"),
        ("export.csv", "Volledige naam;Bedrijfsnaam;E-mailadres;Telefoonnummer;Herkomst;Opmerkingen"),
        ("export.csv", "Imię i nazwisko;Nazwa firmy;Adres e-mail;Numer telefonu;Źródło;Uwagi"),
        ("лиды.csv", "ФИО;Компания;Электронная почта;Телефон;Источник;Комментарий"),
    ] {
        let (_, columns) = read(file, &format!("{header}\nAnn Lee;Acme;ann@acme.example;+34 600 111 222;Web;Hola\nBo Kim;Bolt;bo@bolt.example;+34 600 111 223;Web;\n"));
        let found = fills(&compiled.ontology, "Lead", "new", &columns);
        let got: Vec<&str> = found.iter().map(|f| f.field.as_str()).collect();
        assert_eq!(got, ["name", "company", "email", "phone", "source", "notes"], "{header}");
    }
    let lead = &compiled.ontology.object_types["Lead"].aliases;
    assert!(named_for("Clientes potenciales (2).xlsx", "Lead", lead) && named_for("лиды_2026.csv", "Lead", lead));
    let client = &compiled.ontology.object_types["Client"].aliases;
    assert!(!named_for("Clientes potenciales.xlsx", "Client", client) && named_for("Клиенты.xlsx", "Client", client));
    let stages: Vec<String> = compiled.ontology.object_types["Lead"].properties["stage"].values.clone();
    for (word, stage) in [("Nuevo", "new"), ("Contacté", "contacted"), ("Perso", "lost"), ("Новый", "new"), ("не интересно", "lost")] {
        assert_eq!(value_meant(word, &stages).as_deref(), Some(stage), "{word}");
    }
    assert_eq!(value_meant("no contactado", &stages), None, "not reached isn't reached");
}

#[test]
fn a_new_field_that_says_who_a_person_is_is_marked_for_erasure_in_any_language() {
    for (label, personal) in [("Teléfono", true), ("Телефон", true), ("Date de naissance", true), ("Geburtstag", true), ("Dirección", true), ("Straße", true), ("Cognome", true), ("Phone 2", true), ("Prioridad", false), ("Betrag", false)] {
        let g = &given_fields(&json!([{ "column": label, "kind": "string" }]), &BTreeSet::new(), BTreeSet::new()).unwrap()[0];
        assert_eq!(property(g, "Lead")["personal"] == true, personal, "{label}");
    }
}

// The drop resolves into the right type. The tests compile CRM into a sample's model, as installing it
// does, and match files against its types without a store: what Sepia finds without a model, and what a model may
// be sent.

use std::path::Path;

fn with_crm() -> sepia_ontology::Compiled {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let pack = sepia_schema::apps::read_pack(&repo.join("samples/apps/crm")).unwrap();
    let inputs = sepia_ontology::read_dir(&repo.join("samples/maritime/model")).unwrap();
    let installed = sepia_schema::apps::install(&inputs.ontology, inputs.bindings.as_deref().unwrap(), &pack, &json!({}), &[]).unwrap();
    sepia_ontology::compile_full(&sepia_ontology::Inputs { ontology: installed.ontology, bindings: Some(installed.bindings), connectors: inputs.connectors })
        .unwrap_or_else(|o| panic!("CRM in maritime doesn't compile: {:#?}", o.errors))
}

fn read(name: &str, csv: &str) -> (Table, Vec<Column>) {
    let table = crate::sheets::read(name, csv.as_bytes(), &crate::sheets::How::default()).unwrap();
    let reading = Reading { decimal_comma: table.delimiter == Some(';'), ..Reading::default() };
    let columns = profile(&table, reading);
    (table, columns)
}

fn filled(found: &[Fill]) -> Vec<(&str, &str, bool)> {
    found.iter().map(|f| (f.column.as_str(), f.field.as_str(), f.taken)).collect()
}

/// Leads as a German CRM exports them: German columns, split by semicolons, the stage and the source in the
/// firm's words, dated as German Excel writes a day.
const LEADS: &str = "\u{feff}Firma;Gewerk;Ort;Website;Telefon;E-Mail;Priorität;Stage;Tags;Quelle;Angelegt\r\n\
    Maler Sommer;Maler / Lackierer;Garching;www.sommer.example;089 1234567;info@sommer.example;hoch;neu;;eigenrecherche 01.12.2026 Paket A;01.12.2026\r\n\
    Huber Sanitär GmbH;Sanitär;München;www.huber.example;089 2345678;kontakt@huber.example;mittel;kein_interesse;;import;18.06.2026\r\n\
    Elektro Brandl;Elektriker;Freising;;08161 98765;;hoch;nicht_erreicht;;import;18.06.2026\r\n\
    Dachdeckerei Ott;Dachdecker;Erding;www.ott.example;08122 55555;ott@ott.example;niedrig;neu;warm;Empfehlung Nordhof (Mail an Jana, 2026-11-17);26.06.2026\r\n\
    Schreinerei Lang;Schreiner;Dachau;www.lang.example;08131 44444;lang@lang.example;hoch;rückruf;;website;03.07.2026\r\n\
    Malerbetrieb Kraus;Maler / Lackierer;München;;089 3456789;kraus@kraus.example;mittel;neu;;eigenrecherche;01.12.2026\r\n";

#[test]
fn german_leads_go_into_crms_lead_by_the_files_name_and_their_german_columns() {
    let compiled = with_crm();
    let ontology = &compiled.ontology;
    let file = "leads_2026-12-21.csv";
    let (table, columns) = read(file, LEADS);
    assert_eq!(columns.iter().find(|c| c.name == "Angelegt").unwrap().kind, "date");

    // The file's name is Lead's, and no other CRM type's.
    let lead = &ontology.object_types["Lead"];
    assert!(named_for(file, "Lead", &lead.aliases));
    for other in ["Client", "Contact", "Opportunity", "Interaction"] {
        assert!(!named_for(file, other, &ontology.object_types[other].aliases), "{other}");
    }
    assert!(named_for("Interessenten (3).xlsx", "Lead", &lead.aliases), "in German too");
    assert!(named_for("prospects-export.csv", "Lead", &lead.aliases), "and by its alias");

    // Each column fills the field that means the same. Firma names the lead, which is a firm, so it fills its name.
    // Stage and Angelegt fill fields Lead.new doesn't take yet: a change lets it take them.
    let found = fills(ontology, "Lead", "new", &columns);
    let mut got = filled(&found);
    got.sort();
    assert_eq!(
        got,
        vec![("Angelegt", "got_on", false), ("E-Mail", "email", true), ("Firma", "name", true), ("Quelle", "source", true), ("Stage", "stage", false), ("Telefon", "phone", true)],
    );
    // The rest are offered as new fields on Lead, named in the model's words.
    let rest: Vec<String> = columns.iter().filter(|c| !found.iter().any(|f| f.column == c.name)).map(|c| offered(c)["label"].as_str().unwrap().to_string()).collect();
    assert_eq!(rest, ["Trade", "City", "Website", "Priority", "Tags"]);

    // Its stages and sources mean Lead's values where that's plain, and nothing where it isn't, which is said.
    let stage = &lead.properties["stage"].values;
    let stages = value_map(&table, "Stage", stage);
    assert_eq!(stages["neu"].as_deref(), Some("new"));
    assert_eq!(stages["kein_interesse"].as_deref(), Some("lost"));
    assert_eq!(stages["nicht_erreicht"], None, "not reached isn't reached");
    assert_eq!(stages["rückruf"], None);
    let source = &lead.properties["source"].values;
    let sources = value_map(&table, "Quelle", source);
    assert_eq!(sources["eigenrecherche 01.12.2026 Paket A"].as_deref(), Some("outbound"));
    assert_eq!(sources["eigenrecherche"].as_deref(), Some("outbound"));
    assert_eq!(sources["Empfehlung Nordhof (Mail an Jana, 2026-11-17)"].as_deref(), Some("referral"));
    assert_eq!(sources["website"].as_deref(), Some("website"));
    assert_eq!(sources["import"], None);
    assert_eq!(value_meant("hoch", &["low".into(), "medium".into(), "high".into()]).as_deref(), Some("high"));
    assert_eq!(value_meant("München", &["muenchen".into(), "koeln".into()]).as_deref(), Some("muenchen"), "as a drafted list keeps it");
}

#[test]
fn an_english_export_fills_lead_by_meaning_and_a_status_fills_its_stage() {
    let compiled = with_crm();
    let file = "Leads export (3).csv";
    let csv = "Full name,Company,Email address,Phone number,Lead source,Status,Created at,Comments\n\
        Ann Lee,Acme,ann@acme.example,+1 555 0100,Web,New,2026-11-02,Wants a quote\n\
        Bo Kim,Bolt,bo@bolt.example,+1 555 0101,Referral,Contacted,2026-11-03,\n\
        Cy Dorn,Dune,cy@dune.example,+1 555 0102,Trade fair,Lost,2026-11-04,Went elsewhere\n\
        Di Ross,Echo,di@echo.example,+1 555 0103,Web,Won,2026-11-05,\n";
    let (table, columns) = read(file, csv);
    assert_eq!(type_name(file), "Lead");
    assert!(named_for(file, "Lead", &compiled.ontology.object_types["Lead"].aliases));
    let found = fills(&compiled.ontology, "Lead", "new", &columns);
    let mut got = filled(&found);
    got.sort();
    assert_eq!(
        got,
        vec![
            ("Comments", "notes", true),
            ("Company", "company", true),
            ("Created at", "got_on", false),
            ("Email address", "email", true),
            ("Full name", "name", true),
            ("Lead source", "source", true),
            ("Phone number", "phone", true),
            ("Status", "stage", false),
        ],
    );
    let stages = value_map(&table, "Status", &compiled.ontology.object_types["Lead"].properties["stage"].values);
    assert_eq!((stages["New"].as_deref(), stages["Lost"].as_deref(), stages["Won"].as_deref()), (Some("new"), Some("lost"), None));
    let sources = value_map(&table, "Lead source", &compiled.ontology.object_types["Lead"].properties["source"].values);
    assert_eq!((sources["Web"].as_deref(), sources["Trade fair"].as_deref()), (Some("website"), Some("event")));
}

#[test]
fn a_file_no_type_fits_is_a_new_type_named_as_one_of_its_records_with_clean_fields() {
    let compiled = with_crm();
    let ontology = &compiled.ontology;
    let file = "Bestellungen export (3).csv";
    let csv = "Bestellnummer;Kunde;Betrag;Datum;Bemerkung\nB-1;Acme;120,50;02.11.2026;eilig\nB-2;Bolt;80,25;03.11.2026;\n";
    let (_, columns) = read(file, csv);
    for ty in ["Lead", "Client", "Contact", "Opportunity", "Interaction"] {
        let t = &ontology.object_types[ty];
        assert!(!named_for(file, ty, &t.aliases), "{ty}");
        for (action, a) in &t.actions {
            if a.target == "none" {
                assert!(fills(ontology, ty, action, &columns).len() < 2, "{ty}.{action} takes this file: {:?}", fills(ontology, ty, action, &columns));
            }
        }
    }
    // So it's drafted as a new type: one order, its fields in the model's words where the lists know them.
    assert_eq!(type_name(file), "Order");
    let named: Vec<String> = columns.iter().map(|c| clean_name(&c.name)).collect();
    assert_eq!(named, ["bestellnummer", "kunde", "amount", "datum", "notes"]);
}

#[test]
fn a_model_not_cleared_for_the_person_is_sent_the_names_of_columns_and_fields_and_never_a_value() {
    let (table, columns) = read("leads_2026-12-21.csv", LEADS);
    let left: Vec<&Column> = columns.iter().filter(|c| ["Gewerk", "Tags"].contains(&c.name.as_str())).collect();
    let fields = vec![json!({ "field": "notes", "kind": "text", "meaning": "What we know about the lead." })];
    let gaps: BTreeMap<String, Vec<String>> = BTreeMap::from([("stage".to_string(), vec!["nicht_erreicht".to_string(), "rückruf".to_string()])]);
    let cells: Vec<String> = table.rows.iter().flat_map(|(_, cells)| cells.iter().map(Cell::text)).filter(|t| t.chars().count() > 2).collect();

    let uncleared = asked_to_fill("Lead", "Someone who might become a client.", &fields, &left, &gaps, false).to_string();
    assert!(uncleared.contains("Gewerk") && uncleared.contains("notes"), "{uncleared}");
    for cell in &cells {
        assert!(!uncleared.contains(cell.as_str()), "a cell reached a model that isn't cleared for it: {cell} in {uncleared}");
    }
    // Cleared for all the person is, it's sent the values Sepia found no meaning for, and only those.
    let cleared = asked_to_fill("Lead", "Someone who might become a client.", &fields, &left, &gaps, true).to_string();
    assert!(cleared.contains("nicht_erreicht") && !cleared.contains("Sommer"), "{cleared}");
}
