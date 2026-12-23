//! Messy files and other languages. Every file in tests/fixtures/import/messy is dropped the
//! way the app drops it, on two samples, maritime and crm, and what Sepia makes of it is held to a line of [`FILES`].
//! Adding a file is adding it to that folder and a line here, and `every_messy_file_is_held_to_something` fails until
//! it has one.
//!
//! Then what the table can't say: a file in a language no list knows, whose type a model chooses from names alone; a
//! file that means two things, which nothing is made from until the person says which; a whole file in Russian, from
//! its drop to its records found again; and how long a large file takes.

use crate::apps::{CRM_CUSTOMERS, World};
use crate::fake_model::FakeModel;
use crate::mail::{http, repo};
use sepia_engine::{Actor, Engine, manager};
use serde_json::{Map, Value, json};

const LEAD: &str = "Lead";

/// What one file must come to: `into` a type that's there, or a `draft` of a new one; `fields`, each with the column
/// that fills it; `first`, what its first row gives; and what Sepia says of it. Only what's written here is compared.
fn files() -> Vec<(&'static str, Value)> {
    vec![
        // Languages.
        ("01_es_clientes_potenciales.csv", json!({ "into": LEAD, "fields": { "name": "Nombre", "phone": "Teléfono", "email": "Correo electrónico", "source": "Origen", "got_on": "Fecha de creación" }, "first": { "name": "Lucía Peña", "phone": "+34 600 111 222" } })),
        ("02_fr_prospects.csv", json!({ "into": LEAD, "fields": { "name": "Nom", "phone": "Téléphone", "email": "Courriel", "got_on": "Créé le" }, "first": { "name": "Élodie Brun", "phone": "0145000001" } })),
        ("03_ru_лиды.csv", json!({ "into": LEAD, "fields": { "name": "Имя", "phone": "Телефон", "email": "Почта", "source": "Источник", "stage": "Этап", "got_on": "Дата создания" }, "first": { "name": "Иван Петров" } })),
        ("08_ar_leads.csv", json!({ "into": LEAD, "columns": ["الاسم", "الشركة", "الهاتف", "المبلغ"], "kinds": { "الهاتف": "string" } })),
        ("05_zh_线索.csv", json!({ "draft": "Record629468", "shown": "Zh 线索", "labels": ["姓名", "公司", "电话", "邮箱", "来源", "阶段", "创建日期"], "kinds": { "电话": "string", "邮箱": "email", "创建日期": "date" } })),
        ("24_пациенты.csv", json!({ "draft": "Patsienty", "shown": "Пациенты", "labels": ["ФИО", "Дата рождения", "Отделение", "Диагноз", "Стоимость"], "kinds": { "Дата рождения": "date", "Стоимость": "money" } })),
        ("25_设备清单.csv", json!({ "draft": "Recordae5e00", "shown": "设备清单", "labels": ["设备名称", "型号", "状态", "数量"], "kinds": { "数量": "integer" } })),
        ("28_turkish_İşler.csv", json!({ "labels": ["İSİM", "ŞEHİR", "TUTAR"], "kinds": { "TUTAR": "money" } })),
        ("26_hives.csv", json!({ "draft": "Hive", "labels": ["Hive", "Queen", "Honey kg", "Inspected", "Mood"], "kinds": { "Honey kg": "decimal", "Inspected": "date" } })),
        ("27_no_text_readings.csv", json!({ "header_row": 0, "columns": ["Column 1", "Column 2"], "rows": 2 })),
        // Encodings.
        ("04_ru_cp1251_leads.csv", json!({ "into": LEAD, "encoding": "windows-1251", "fields": { "name": "Имя" }, "first": { "name": "Иван Петров" } })),
        ("06_zh_gb18030_leads.csv", json!({ "into": LEAD, "encoding": "gb18030", "columns": ["姓名", "公司", "电话", "邮箱", "来源", "阶段", "创建日期"] })),
        ("07_ja_sjis_leads.csv", json!({ "into": LEAD, "encoding": "Shift_JIS", "columns": ["氏名", "会社名", "電話", "メール"] })),
        ("09_pl_cp1250_leads.csv", json!({ "into": LEAD, "encoding": "windows-1250", "columns": ["Imię i nazwisko", "Firma", "Telefon"], "fields": { "phone": "Telefon" } })),
        // Layouts.
        ("10_title_rows_leads.csv", json!({ "into": LEAD, "header_row": 4, "rows": 2, "fields": { "name": "Name", "email": "Email", "phone": "Phone", "stage": "Stage" } })),
        ("b07_title_leads.csv", json!({ "into": LEAD, "header_row": 2, "rows": 2, "fields": { "name": "Name" } })),
        ("11_sep_line_leads.csv", json!({ "into": LEAD, "rows": 2, "fields": { "name": "Name", "email": "Email", "phone": "Phone" }, "first": { "phone": "111" } })),
        ("12_pipe_leads.csv", json!({ "into": LEAD, "rows": 2, "fields": { "name": "Name", "email": "Email", "phone": "Phone" } })),
        ("13_no_header_leads.csv", json!({ "into": LEAD, "header_row": 0, "rows": 2, "columns": ["Column 1", "Column 2", "Column 3"] })),
        ("14_unclosed_quote_leads.csv", json!({ "into": LEAD, "rows": 3, "quotes": { "rows": [3], "count": 1 }, "fields": { "name": "Name", "email": "Email" } })),
        ("15_ragged_dupe_headers_leads.csv", json!({ "into": LEAD, "rows": 3, "columns": ["Name", "Email", "Email (2)", "Column 4", "Phone", "Column 6", "Column 7"] })),
        ("22_empty.csv", json!({ "refused": "bad_file", "message": "This file is empty" })),
        ("23_header_only_leads.csv", json!({ "into": LEAD, "rows": 0, "counts": { "new": 0 } })),
        // Cells.
        ("17_nulls_mixed_dates_leads.csv", json!({ "into": LEAD, "rows": 5, "nothing": ["N/A", "NULL", "-", "n/a", "#N/A", "0000-00-00"] })),
        ("29_na_in_a_new_type.csv", json!({ "draft": "NaInANewType", "kinds": { "Fired on": "date", "Fee": "integer" }, "nothing": ["N/A", "#N/A", "-"] })),
        ("18_us_dates_leads.csv", json!({ "into": LEAD, "fields": { "got_on": "Got on" }, "kinds": { "Got on": "date" }, "dates_open": 0 })),
        ("19_invisible_leads.csv", json!({ "into": LEAD, "columns": ["Name", "E\u{2011}mail", "Phone"], "fields": { "email": "E\u{2011}mail" }, "counts": { "new": 2, "repeated": 2 }, "first": { "name": "Ann Lee" } })),
        ("b04_nfd_leads.csv", json!({ "into": LEAD, "counts": { "new": 2, "repeated": 2 }, "first": { "name": "José Ruiz" } })),
        ("20_nul_control_leads.csv", json!({ "into": LEAD, "first": { "name": "Ann Lee" } })),
        ("b01_nul_leads.csv", json!({ "into": LEAD })),
        ("b10_rtl_طلبات_leads.csv", json!({ "into": LEAD, "first": { "name": "evil" }, "hidden": 1 })),
        ("b05_phones_visits.csv", json!({ "kinds": { "Telephone": "string", "Room": "integer" } })),
        ("b06_phones_plus_visits.csv", json!({ "kinds": { "Telephone": "string", "IBAN digits": "string" } })),
        ("b09_total_leads.csv", json!({ "into": LEAD, "rows": 1, "total_row": 3 })),
        ("b03_mojibake_leads.csv", json!({ "into": LEAD, "columns": ["Name", "Email"] })),
    ]
}

/// What the import said of a file, in the words of [`files`].
fn summary(plan: &Value) -> Value {
    if plan.get("error").is_some() {
        return json!({ "refused": plan["error"], "message": plan["message"] });
    }
    let (file, checked, draft) = (&plan["file"], &plan["checked"], &plan["draft"]);
    let mut fields = Map::new();
    for (field, column) in checked["mapping"].as_object().into_iter().flatten().chain(checked["not_taken"].as_object().into_iter().flatten()) {
        fields.insert(field.clone(), column.clone());
    }
    let profile = plan["profile"].as_array().cloned().unwrap_or_default();
    let list = |of: &Value, key: &str| -> Value { of.as_array().into_iter().flatten().map(|f| f[key].clone()).collect() };
    json!({
        "into": plan["into"],
        "draft": draft["type"],
        "shown": draft["label"],
        "labels": list(&draft["fields"], "label"),
        "fields": fields,
        "columns": list(&plan["profile"], "name"),
        "kinds": profile.iter().map(|c| (c["name"].as_str().unwrap().to_string(), c["kind"].clone())).collect::<Map<_, _>>(),
        "counts": checked["counts"],
        "first": checked["first"],
        "rows": file["rows"],
        "header_row": file["header_row"],
        "encoding": file["encoding"],
        "quotes": file["quotes"],
        "total_row": file["total_row"],
        "hidden": file["hidden"]["count"],
        // A new type's are its columns' own, since nothing is checked into a type that isn't there.
        "nothing": if checked.is_object() { list(&checked["nothing"], "text") } else { profile.iter().flat_map(|c| c["nothing"].as_array().cloned().unwrap_or_default()).collect() },
        "dates_open": checked["dates"].as_array().map_or(0, |d| d.iter().filter(|d| d["given"].is_null()).count()),
    })
}

/// Whether what was said holds everything that's wanted: each named value, and a list or a set as a whole, except
/// `nothing`, whose texts may come in any order.
fn missing(wanted: &Value, said: &Value, at: &str, out: &mut Vec<String>) {
    match (wanted, said) {
        (Value::Object(w), Value::Object(_)) => {
            for (key, value) in w {
                missing(value, &said[key], &format!("{at}.{key}"), out);
            }
        }
        (Value::Array(w), Value::Array(s)) if at.ends_with(".nothing") => {
            for text in s.iter().filter(|t| !w.contains(t)) {
                out.push(format!("{at}: {text} was read as empty"));
            }
            if s.is_empty() {
                out.push(format!("{at}: nothing was read as empty"));
            }
        }
        (Value::String(w), Value::String(s)) if at.ends_with(".message") => {
            if !s.starts_with(w.as_str()) {
                out.push(format!("{at}: wanted {w}, got {s}"));
            }
        }
        _ if wanted != said => out.push(format!("{at}: wanted {wanted}, got {said}")),
        _ => {}
    }
}

fn base64(bytes: &[u8]) -> String {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

fn messy(name: &str) -> Value {
    json!({ "name": name, "content_base64": base64(&std::fs::read(repo().join("tests/fixtures/import/messy").join(name)).unwrap()) })
}

fn import(e: &mut Engine<'_>, who: &Actor, args: Value) -> Value {
    e.call(who, "import", &args)
}

fn ok(answer: Value) -> Value {
    assert!(answer.get("error").is_none(), "{answer}");
    answer
}

/// A file dropped with one more argument.
fn with(file: &Value, more: Value) -> Value {
    let mut args = file.clone();
    for (key, value) in more.as_object().unwrap() {
        args[key] = value.clone();
    }
    args
}

/// Drops every file on a world, as the person who may do all of it, and says every way one isn't what it should be.
fn hold(w: &World) {
    let live = w.live_model();
    let mut e = Engine::open(&live, &w.store).unwrap();
    let fiona = w.person(&mut e, "fiona");
    let mut wrong = Vec::new();
    for (name, wanted) in files() {
        let file = messy(name);
        let mut plan = import(&mut e, &fiona, file.clone());
        // What the first row would become, where the file goes into a type that's there.
        if let Some(ty) = plan["into"].as_str().map(str::to_string) {
            let checked = import(&mut e, &fiona, with(&file, json!({ "type": ty })));
            plan["checked"]["first"] = checked["rows"][0]["params"].clone();
        }
        let said = summary(&plan);
        let mut out = Vec::new();
        missing(&wanted, &said, "", &mut out);
        if !out.is_empty() {
            wrong.push(format!("{name}\n    {}", out.join("\n    ")));
        }
    }
    assert!(wrong.is_empty(), "{} files aren't read as they should be:\n{}", wrong.len(), wrong.join("\n"));
    assert_eq!(w.count("SELECT count(*) FROM objects.\"Lead\""), 0, "checking a file made something");
}

#[test]
fn every_messy_file_is_held_to_something() {
    let held: Vec<&str> = files().iter().map(|(name, _)| *name).collect();
    for entry in std::fs::read_dir(repo().join("tests/fixtures/import/messy")).unwrap() {
        let name = entry.unwrap().file_name().to_string_lossy().to_string();
        assert!(held.contains(&name.as_str()), "{name} isn't tested: add a line for it to `files` in crates/worker/tests/messy.rs");
    }
}

fn maritime() -> World {
    let w = World::new("samples/maritime/model", "");
    w.change(json!({ "install_app": "crm", "joins": {} }));
    w
}

#[test]
fn on_maritime_every_messy_file_is_read_as_it_should_be() {
    hold(&maritime());
}

#[test]
fn on_crm_every_messy_file_is_read_as_it_should_be() {
    let w = World::new("samples/crm", CRM_CUSTOMERS);
    w.change(json!({ "install_app": "crm", "joins": { "Client": { "take_over": "Customer" }, "Opportunity": { "as": "Deal" } } }));
    hold(&w);
}

/// A file no list can place, in a language they don't know: the model that's set says which type it's for, told the
/// columns' and the types' names and nothing else, whatever it's cleared for. What it says is only taken when the
/// person may import into it, and one that knows none leaves a new type drafted, as without a model.
#[test]
fn on_maritime_a_model_places_a_file_no_list_knows_from_its_columns_names_alone() {
    let w = maritime();
    let live = w.live_model();
    let mut e = Engine::open(&live, &w.store).unwrap();
    let (rosa, paul) = (w.person(&mut e, "rosa"), w.person(&mut e, "paul"));
    // Greek: a name, a company, a phone and an email.
    let csv = "Ονοματεπώνυμο,Εταιρεία,Τηλέφωνο,Ηλ. ταχυδρομείο\nΝίκος Παππάς,Αιγαίο ΑΕ,+30 210 1234567,nikos@aigaio.example\nΕλένη Βλάχου,Ιόνιο ΟΕ,+30 210 7654321,eleni@ionio.example\n";
    let file = json!({ "name": "εξαγωγή-απόρρητο.csv", "content_base64": base64(csv.as_bytes()) });
    let alone = ok(import(&mut e, &rosa, file.clone()));
    assert!(alone["into"].is_null() && alone["draft"].is_object(), "{alone}");

    // Cleared for everything Rosa is, so nothing but the rule keeps the cells and the file's name from it.
    let model = FakeModel::start();
    let all = live.ontology.compartments.clone();
    let url = model.url();
    let endpoint = sepia_gateway::NewEndpoint { name: "high", url: &url, model: "fake-model", runs: "inside", highest_level: "restricted", compartments: &all, key_env: None, dimensions: None, closest_distance: None };
    sepia_gateway::add(&mut w.client(), &live.ontology.levels, &endpoint).unwrap();
    sepia_gateway::assign(&mut w.client(), "modelling", "high").unwrap();
    let script = json!([
        { "text": "{\"type\": \"Lead\"}" },
        { "text": "{\"columns\": {\"Ονοματεπώνυμο\": \"name\", \"Τηλέφωνο\": \"phone\", \"Ηλ. ταχυδρομείο\": \"email\"}}" },
    ]);
    http(model.port as u64, "POST", "/_script", &script.to_string());
    let placed = ok(import(&mut e, &rosa, file.clone()));
    assert_eq!((placed["into"].as_str(), placed["fits"][0]["by"].as_str()), (Some("Lead"), Some("model")), "{placed}");
    assert_eq!(placed["checked"]["mapping"]["name"], "Ονοματεπώνυμο", "{placed}");
    assert_eq!(placed["checked"]["counts"]["new"], 2, "{placed}");
    let heard: Value = serde_json::from_str(http(model.port as u64, "GET", "/_requests", "").split("\r\n\r\n").last().unwrap()).unwrap();
    let first = heard["chat"][0].to_string();
    assert!(first.contains("Ονοματεπώνυμο") && first.contains("Lead"), "{first}");
    for held in ["Νίκος", "Αιγαίο", "210 1234567", "aigaio", "απόρρητο"] {
        assert!(!first.contains(held), "{held} went to the model that chooses the type: {first}");
    }

    // A type that isn't one Rosa may import into is no answer, and neither is none. Paul may import into nothing, so
    // nothing is asked for him.
    for said in ["{\"type\": \"Vessel\"}", "{\"type\": null}", "Lead, I think"] {
        let other = with(&file, json!({ "content_base64": base64(csv.replace("Εταιρεία", &format!("Εταιρεία {}", said.len())).as_bytes()) }));
        http(model.port as u64, "POST", "/_script", &json!([{ "text": said }, { "text": "{}" }]).to_string());
        let left = ok(import(&mut e, &rosa, other));
        assert!(left["into"].is_null() && left["draft"].is_object(), "{said}: {left}");
    }
    http(model.port as u64, "POST", "/_script", "[]");
    let his = ok(import(&mut e, &paul, file));
    assert!(his["into"].is_null() && his.get("draft").is_none(), "{his}");
}

/// A file that can be read two ways isn't imported until the person says which, once for the whole column or file: days
/// that could be months, and an encoding whose letters fit two languages.
#[test]
fn on_maritime_what_a_file_cant_settle_is_asked_once_and_nothing_is_made_before() {
    let w = maritime();
    let live = w.live_model();
    let mut e = Engine::open(&live, &w.store).unwrap();
    let fiona = w.person(&mut e, "fiona");
    let started = manager::start_onboarding(&mut e, &fiona, &w.worker(), &json!({ "add_fields": { "type": "Lead", "action": "new", "fields": [{ "column": "Got on", "field": "got_on" }] } }));
    let name = started["name"].as_str().unwrap_or_else(|| panic!("{started}")).to_string();
    ok(manager::onboarding_step(&mut e, &fiona, &w.worker(), &name, &json!({ "do": "approve" })));
    ok(manager::onboarding_step(&mut e, &fiona, &w.worker(), &name, &json!({ "do": "publish" })));
    let live = w.live_model();
    let mut e = Engine::open(&live, &w.store).unwrap();
    let fiona = w.person(&mut e, "fiona");
    let got_on = |e: &mut Engine<'_>, name: &str| {
        let found = ok(e.call(&fiona, "query", &json!({ "type": "Lead", "filter": format!("name == '{name}'"), "fields": ["got_on"] })));
        found["records"][0]["fields"]["got_on"].clone()
    };

    // 3 April or 4 March: the column never says, so it's asked for, and nothing is made until it's answered.
    let open = json!({ "name": "leads.csv", "type": "Lead", "content_base64": base64("Name,Got on\nAnn Lee,03/04/2026\nBo Kim,05/06/2026\n".as_bytes()) });
    let checked = ok(import(&mut e, &fiona, open.clone()));
    assert_eq!(checked["dates"][0]["column"], "Got on", "{checked}");
    assert_eq!((checked["dates"][0]["given"].is_null(), checked["counts"]["new"].as_i64()), (true, Some(2)), "{checked}");
    let refused = import(&mut e, &fiona, with(&open, json!({ "dry_run": false, "key": "days-0" })));
    assert_eq!(refused["error"], "which_dates", "{refused}");
    assert_eq!(w.count("SELECT count(*) FROM objects.\"Lead\""), 0);
    let made = ok(import(&mut e, &fiona, with(&open, json!({ "dry_run": false, "key": "days-1", "dates": { "Got on": "month" } }))));
    assert_eq!(made["done"], 2, "{made}");
    assert_eq!(got_on(&mut e, "Ann Lee"), "2026-03-04");

    // One day past the twelfth settles the whole column, so nobody is asked.
    let american = with(&messy("18_us_dates_leads.csv"), json!({ "type": "Lead", "dry_run": false, "key": "us-1", "match_on": ["email"] }));
    let made = ok(import(&mut e, &fiona, american));
    assert_eq!(made["done"], 3, "{made}");
    assert_eq!(got_on(&mut e, "Bo Kim"), "2026-05-06", "the first file's own");
    assert_eq!(w.count("SELECT count(*) FROM objects.\"Lead\" WHERE got_on = '2026-11-14'"), 1);

    // Dates written in words, and in other scripts' digits.
    let words = "Name,Got on\nCy Falk,03 Nov 2026\nDi Voss,2026年11月4日\nEd Fox,٢٠٢٦-١١-٠٥\nFi Gil,２０２６/１１/０６\nGo Hart,7 novembre 2026\nHa Ito,8 ноября 2026 г.\n";
    let made = ok(import(&mut e, &fiona, json!({ "name": "leads.csv", "type": "Lead", "content_base64": base64(words.as_bytes()), "dry_run": false, "key": "words-1" })));
    assert_eq!(made["done"], 6, "{made}");
    for (name, day) in [("Cy Falk", "2026-11-03"), ("Di Voss", "2026-11-04"), ("Ed Fox", "2026-11-05"), ("Fi Gil", "2026-11-06"), ("Go Hart", "2026-11-07"), ("Ha Ito", "2026-11-08")] {
        assert_eq!(got_on(&mut e, name), day, "{name}");
    }
}

/// A whole file in Russian, dropped, made into a type and imported: its names in the model are plain, everything a
/// person reads is in the file's own words, and its records are found again however they're typed.
#[test]
fn on_crm_a_russian_file_becomes_a_type_read_in_its_own_words_and_its_records_are_found() {
    let w = World::new("samples/crm", CRM_CUSTOMERS);
    let live = w.live_model();
    let mut e = Engine::open(&live, &w.store).unwrap();
    let fiona = w.person(&mut e, "fiona");
    let file = messy("24_пациенты.csv");
    let mut draft = ok(import(&mut e, &fiona, with(&file, json!({ "draft": true }))))["draft"].clone();
    // The department is a list of two, kept as its own words.
    for f in draft["fields"].as_array_mut().unwrap() {
        if f["column"] == "Отделение" {
            f["kind"] = json!("enum");
            f["choices"] = json!(["Кардиология", "Хирургия"]);
        }
    }
    let started = manager::start_onboarding(&mut e, &fiona, &w.worker(), &json!({ "from_file": draft }));
    let name = started["name"].as_str().unwrap_or_else(|| panic!("{started}")).to_string();
    ok(manager::onboarding_step(&mut e, &fiona, &w.worker(), &name, &json!({ "do": "approve" })));
    ok(manager::onboarding_step(&mut e, &fiona, &w.worker(), &name, &json!({ "do": "publish" })));
    let live = w.live_model();
    let ty = draft["type"].as_str().unwrap().to_string();
    let t = &live.ontology.object_types[&ty];
    assert!(t.properties.keys().all(|p| p.is_ascii()), "{:?}", t.properties.keys());
    // A birthday and a name are personal, so erasing a person clears them.
    let born = started["columns"].as_object().unwrap().iter().find(|(_, c)| *c == "Дата рождения").unwrap().0.clone();
    assert!(t.properties[&born].personal, "{:?}", t.properties[&born]);
    let mut e = Engine::open(&live, &w.store).unwrap();
    let fiona = w.person(&mut e, "fiona");
    let made = ok(import(&mut e, &fiona, with(&file, json!({ "type": ty, "columns": started["columns"], "dry_run": false, "key": "ru-1" }))));
    assert_eq!((made["done"].as_i64(), made["counts"]["problem"].as_i64()), (Some(4), Some(0)), "{made}");
    // The type and its fields are read in the file's words.
    let said = ok(e.call(&fiona, "search_model", &json!({ "query": ty })));
    assert!(["ФИО", "Дата рождения", "Отделение", "Кардиология"].iter().all(|word| said.to_string().contains(word)), "{said}");
    let catalog = ok(e.call(&fiona, "catalog", &json!({})));
    let mine = catalog["types"].as_array().unwrap().iter().find(|t| t["name"] == ty.as_str()).unwrap();
    assert_eq!(mine["label"], "Пациенты", "{mine}");
    for typed in ["Елкин", "Ёлкин", "петр елкин", "ЩУКИНА", "Анна"] {
        let found = ok(e.call(&fiona, "search", &json!({ "query": typed })));
        assert!(!found["results"].as_array().unwrap().is_empty(), "{typed}: {found}");
    }
}

/// How long a large file takes, printed with `-- --nocapture`: every row of one is read, up to what the most rows are,
/// and one over that says how many are left out before anything is made.
#[test]
fn on_maritime_a_file_past_five_thousand_rows_is_read_whole_and_one_past_the_most_says_whats_left_out() {
    use std::time::Instant;
    let w = maritime();
    let live = w.live_model();
    let mut e = Engine::open(&live, &w.store).unwrap();
    let fiona = w.person(&mut e, "fiona");
    let leads = |rows: usize| {
        let mut csv = String::from("Name,Email,Phone\n");
        for i in 0..rows {
            csv.push_str(&format!("Person {i},p{i}@x.example,+49 89 {i:07}\n"));
        }
        json!({ "name": "leads.csv", "content_base64": base64(csv.as_bytes()) })
    };
    let clock = Instant::now();
    let six = ok(import(&mut e, &fiona, leads(6_000)));
    println!("timing: checking 6,000 rows took {} ms", clock.elapsed().as_millis());
    assert_eq!((six["checked"]["counts"]["new"].as_i64(), six["file"]["left_out"].as_i64()), (Some(6_000), Some(0)), "{}", six["file"]);
    let clock = Instant::now();
    let most = ok(import(&mut e, &fiona, leads(50_012)));
    println!("timing: checking 50,000 rows took {} ms", clock.elapsed().as_millis());
    assert_eq!((most["checked"]["counts"]["new"].as_i64(), most["file"]["left_out"].as_i64()), (Some(50_000), Some(12)), "{}", most["file"]);
    let clock = Instant::now();
    let some = ok(import(&mut e, &fiona, with(&leads(1_000), json!({ "type": "Lead", "dry_run": false, "key": "big-1" }))));
    println!("timing: importing 1,000 rows took {} ms", clock.elapsed().as_millis());
    assert_eq!(some["done"], 1_000);
    assert_eq!(w.count("SELECT count(*) FROM objects.\"Lead\""), 1_000);
}
