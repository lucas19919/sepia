//! Search over what documents and email say: that it finds the right passage, and never one the reader can't read. It
//! runs the real local models. Needs `docker compose up` in `deploy/`, and `py -3 deploy/get_model.py`.
//!
//! The documents, email and questions are a made-up machine builder's, in `tests/fixtures/retrieval`. Each question
//! names the document or thread that answers it, and words the right passage holds. The `held_back` ones were written
//! after the ranking was settled, and nothing is tuned on them, so they say how it does on questions it hasn't seen.

use crate::store;
use postgres::{Client, NoTls};
use sepia_engine::{Actor, Engine, actors};
use sepia_ontology::{Compiled, Inputs, compile_full};
use sepia_search::local;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::io::Write;
use std::process::{Command, Stdio};

const MODEL: &str = r#"
language: "0.1"
levels: [public, internal, confidential, restricted]
compartments: [procurement]
object_types:
  Supplier:
    meaning: "A firm we buy from."
    title: name
    properties:
      name: { type: string, required: true, search: semantic, meaning: "Its name." }
    security:
      read: { level: internal, compartments: [procurement] }
  Email:
    meaning: "A thread of mail with someone outside the firm."
    title: subject
    properties:
      subject: { type: string, meaning: "The thread's subject." }
      correspondent: { type: string, meaning: "Who last wrote." }
      state:
        type: enum
        values: { waiting_on_us: "Theirs was last.", waiting_on_them: "Ours was last.", closed: "Done." }
        meaning: "Whose turn it is."
      first_message_at: { type: timestamp, meaning: "Its first message." }
      last_message_at: { type: timestamp, meaning: "Its latest message." }
      message_count: { type: integer, meaning: "How many messages." }
      last_message_id: { type: string, meaning: "The latest message's id." }
    security:
      read: { level: internal }
      properties:
        subject: { level: SUBJECT }
"#;

const DATA: &str = r#"
INSERT INTO sepia.model_versions (version, language, model) VALUES ('{version}', '0.1', '{}');
INSERT INTO sepia.syncs (version) VALUES ('{version}');
INSERT INTO objects."Supplier" (_id, _level, _first_sync, _last_change, name) VALUES
    ('s1', 1, 1, 1, 'Harzfeld Gusstechnik'),
    ('s2', 2, 1, 1, 'Brennwald Antriebe');
"#;

struct Fixture {
    compiled: Compiled,
    name: String,
    dsn: String,
}

impl Fixture {
    /// A store whose threads' subjects need `subject` to read.
    fn new(subject: &str) -> Self {
        let compiled = compile_full(&Inputs { ontology: MODEL.replace("SUBJECT", subject), bindings: None, connectors: Vec::new() })
            .unwrap_or_else(|outcome| panic!("the test model doesn't compile: {:#?}", outcome.errors));
        let (name, dsn) = store::seeded("retrieval", &compiled.ontology, &DATA.replace("{version}", &compiled.version));
        Self { compiled, name, dsn }
    }

    fn client(&self) -> Client {
        Client::connect(&self.dsn, NoTls).unwrap()
    }

    fn engine(&self) -> Engine<'_> {
        Engine::open(&self.compiled, &self.dsn).unwrap()
    }

    fn actor(&self, e: &mut Engine<'_>, id: &str, level: &str, compartments: &[&str]) -> Actor {
        let compartments: Vec<String> = compartments.iter().map(|c| c.to_string()).collect();
        let token = actors::add(&mut self.client(), &self.compiled.ontology, id, "person", level, &compartments, None).unwrap();
        e.authenticate(&token).unwrap()
    }

    fn index(&self) {
        let built = sepia_search::index::update(&mut self.client(), &self.compiled).unwrap();
        assert!(built.get("problem").is_none(), "{built}");
    }

    /// Files a message into a thread of its own, as the outbox worker does.
    fn mail(&self, id: &str, level: i32, subject: &str, body: &str) {
        let mut client = self.client();
        client
            .execute(
                "INSERT INTO objects.\"Email\" (_id, _level, _first_sync, _last_change, subject, correspondent, state, message_count) VALUES ($1, $2, 1, 1, $3, 'ann@vogt.example', 'waiting_on_us', 1)",
                &[&id, &level, &subject],
            )
            .unwrap();
        client
            .execute(
                "INSERT INTO sepia.email_messages (system, thread_type, thread_id, message_key, direction, sender, subject, body) VALUES ('mailbox', 'Email', $1, $1, 'in', 'ann@vogt.example', $2, $3)",
                &[&id, &subject, &body],
            )
            .unwrap();
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        store::drop(&self.name);
    }
}

fn keep(e: &mut Engine<'_>, by: &Actor, id: &str, level: &str, on: &[&str], text: &str) {
    let links: Vec<Value> = on.iter().map(|o| json!({ "object": o })).collect();
    let kept = e.call(by, "ingest_document", &json!({ "id": id, "source": "files", "filename": format!("{id}.pdf"), "level": level, "links": links, "chunks": [{ "text": text }] }));
    assert!(kept.get("error").is_none(), "{kept}");
}

fn ids(passages: &Value) -> Vec<String> {
    passages.as_array().into_iter().flatten().map(|p| p["document_id"].as_str().or(p["object"].as_str()).unwrap().to_string()).collect()
}

/// What a tool finds, as the documents and threads its passages are from.
fn found(e: &mut Engine<'_>, by: &Actor, tool: &str, query: &str) -> Vec<String> {
    let seen = e.call(by, tool, &json!({ "query": query }));
    assert!(seen.get("error").is_none(), "{seen}");
    ids(&seen[if tool == "search" { "passages" } else { "hits" }])
}

fn fixture(name: &str) -> Value {
    let path = format!("{}/../../tests/fixtures/retrieval/{name}.json", env!("CARGO_MANIFEST_DIR"));
    serde_json::from_str(&std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"))).unwrap()
}

/// Each document's pages cut into passages by the connectors, as a file is when it's kept.
fn cut(documents: &Value) -> Value {
    const CUT: &str = "import json, sys\nfrom sepia_connectors.documents import chunk_pages\nsys.stdout.reconfigure(encoding='utf-8')\nprint(json.dumps({name: chunk_pages(pages) for name, pages in json.loads(sys.stdin.buffer.read()).items()}))";
    let python: Vec<String> = std::env::var("SEPIA_PYTHON").unwrap_or_else(|_| "python".to_string()).split_whitespace().map(str::to_string).collect();
    let mut child = Command::new(&python[0])
        .args(&python[1..])
        .args(["-c", CUT])
        .env("PYTHONPATH", concat!(env!("CARGO_MANIFEST_DIR"), "/../../connectors"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("Python runs. Set SEPIA_PYTHON, such as `py -3` on Windows");
    child.stdin.take().unwrap().write_all(documents.to_string().as_bytes()).unwrap();
    let done = child.wait_with_output().unwrap();
    assert!(done.status.success(), "the connectors couldn't cut the documents");
    serde_json::from_slice(&done.stdout).unwrap()
}

/// Asks each question, and gives how many have their answer in the first five passages, how many have it first, and
/// which don't have it.
fn asked(e: &mut Engine<'_>, by: &Actor, tool: &str, questions: &Value) -> (usize, usize, String) {
    let plain = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut kinds: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    let (mut missed, mut first) = (Vec::new(), 0);
    for q in questions.as_array().unwrap() {
        let (question, from, holds) = (q["q"].as_str().unwrap(), q["doc"].as_str().unwrap(), plain(q["gold"].as_str().unwrap()));
        let seen = e.call(by, tool, &json!({ "query": question, "limit": 5 }));
        let passages = &seen[if tool == "search" { "passages" } else { "hits" }];
        let at = passages.as_array().into_iter().flatten().take(5).position(|p| {
            let source = p["document_id"].as_str().or(p["object"].as_str()).unwrap_or_default();
            (from == "*" || source == from || source == format!("Email/{from}")) && plain(p["text"]["untrusted_text"].as_str().unwrap()).contains(&holds)
        });
        let kind = kinds.entry(q["kind"].as_str().unwrap().to_string()).or_default();
        kind.1 += 1;
        first += usize::from(at == Some(0));
        if at.is_some() {
            kind.0 += 1;
        } else {
            missed.push(format!("{question} ({})", ids(passages).join(", ")));
        }
    }
    let right = kinds.values().map(|(right, _)| right).sum();
    (right, first, format!("{right} of {}, {first} of them first: {kinds:?}\nmissed:\n  {}", questions.as_array().unwrap().len(), missed.join("\n  ")))
}

/// The floors are one to three under what it does now, because the quantized models' numbers differ a little from one
/// processor to the next. A change that finds more should raise them. `SEPIA_TRY_SEARCH` and `SEPIA_TRY_RERANK` name other
/// models on this machine to put these questions to.
#[test]
fn the_right_passage_is_among_the_first_five_and_mostly_first() {
    let f = Fixture::new("internal");
    let mut e = f.engine();
    let reader = f.actor(&mut e, "reader", "internal", &["procurement"]);
    for (name, passages) in cut(&fixture("documents")).as_object().unwrap() {
        let kept = e.call(&reader, "ingest_document", &json!({ "id": name, "source": "files", "filename": name, "level": "internal", "chunks": passages }));
        assert!(kept.get("error").is_none(), "{kept}");
    }
    for m in fixture("email").as_array().unwrap() {
        f.mail(m["id"].as_str().unwrap(), 1, m["subject"].as_str().unwrap(), m["body"].as_str().unwrap());
    }
    for (job, named) in [("embeddings", "SEPIA_TRY_SEARCH"), ("reranking", "SEPIA_TRY_RERANK")] {
        if let Ok(model) = std::env::var(named) {
            local::assign(&mut f.client(), job, &format!("local:{model}")).unwrap();
        }
    }
    f.index();
    let questions = fixture("questions");
    let mut low = Vec::new();
    for (tool, asked_of, floor, first_floor) in [("search_documents", "documents", 35, 28), ("search_documents", "held_back", 23, 20), ("search", "email", 7, 7)] {
        let (right, first, said) = asked(&mut e, &reader, tool, &questions[asked_of]);
        println!("{asked_of}, {said}\n");
        if right < floor || first < first_floor {
            low.push(format!("{asked_of} needs {floor}, and {first_floor} of them first: {said}"));
        }
    }
    assert!(low.is_empty(), "{}", low.join("\n"));
    // What's about nothing here is found by neither, rather than the least bad passage.
    assert_eq!(found(&mut e, &reader, "search", "Rezept für Apfelkuchen"), Vec::<String>::new());
}

#[test]
fn what_a_hidden_document_says_is_found_by_nobody_below_it() {
    let f = Fixture::new("internal");
    let mut e = f.engine();
    let (lead, buyer, clerk) = (f.actor(&mut e, "lead", "confidential", &["procurement"]), f.actor(&mut e, "buyer", "internal", &["procurement"]), f.actor(&mut e, "clerk", "internal", &[]));
    keep(&mut e, &lead, "terms", "internal", &["Supplier/s1"], "Invoices are paid within thirty days of their arrival.");
    keep(&mut e, &lead, "memo", "internal", &["Supplier/s2"], "Our supplier is close to bankruptcy and can't pay its workers.");
    keep(&mut e, &lead, "board", "confidential", &[], "The board wants to close the plant in Harzfeld next year.");
    f.index();
    for (query, hidden) in [("bankruptcy", "memo"), ("a firm running out of money", "memo"), ("close the plant", "board"), ("Werksschließung geplant", "board")] {
        for tool in ["search", "search_documents"] {
            assert!(found(&mut e, &lead, tool, query).contains(&hidden.to_string()), "{tool} {query}");
            for below in [&buyer, &clerk] {
                let seen = e.call(below, tool, &json!({ "query": query })).to_string();
                assert!(!seen.contains(hidden) && !seen.contains("bankruptcy") && !seen.contains("the plant"), "{tool} {query}: {seen}");
            }
        }
        assert!(!e.call(&buyer, "find", &json!({ "text": query })).to_string().contains(hidden), "{query}");
    }
    // A document linked to a record is at that record's compartment too.
    assert_eq!(found(&mut e, &buyer, "search", "when do we pay invoices"), ["terms"]);
    assert_eq!(found(&mut e, &clerk, "search", "when do we pay invoices"), Vec::<String>::new());
    // Raised after it was embedded, it's gone at once, by meaning as by words.
    f.client().batch_execute("UPDATE objects.\"Supplier\" SET _level = 2 WHERE _id = 's1'").unwrap();
    for query in ["invoices", "when do we have to settle a bill"] {
        assert_eq!(found(&mut e, &buyer, "search", query), Vec::<String>::new(), "{query}");
        assert_eq!(found(&mut e, &buyer, "search_documents", query), Vec::<String>::new(), "{query}");
    }
}

#[test]
fn what_is_hidden_doesnt_move_what_isnt() {
    let f = Fixture::new("internal");
    let mut e = f.engine();
    let (lead, buyer) = (f.actor(&mut e, "lead", "confidential", &["procurement"]), f.actor(&mut e, "buyer", "internal", &["procurement"]));
    for (id, text) in [("valve", "The valve is checked in spring."), ("pump", "The pump is checked in autumn."), ("both", "Valve and pump share one warranty."), ("door", "The door is painted in spring.")] {
        keep(&mut e, &lead, id, "internal", &[], text);
    }
    f.index();
    let before = found(&mut e, &buyer, "search_documents", "pump warranty spring");
    assert!(before.len() > 2, "{before:?}");
    // Eighty passages the buyer can't read, all closer to the question, neither take a place nor say how rare its words are.
    for n in 0..80 {
        keep(&mut e, &lead, &format!("secret-{n}"), "confidential", &[], &format!("The spring pump warranty of plant {n} covers the pump."));
    }
    f.index();
    assert_eq!(found(&mut e, &buyer, "search_documents", "pump warranty spring"), before);
    assert_eq!(found(&mut e, &lead, "search_documents", "pump warranty spring").iter().filter(|id| id.starts_with("secret")).count(), 10);
}

#[test]
fn email_is_found_only_by_who_may_read_its_thread() {
    let f = Fixture::new("confidential");
    let mut e = f.engine();
    let (lead, buyer) = (f.actor(&mut e, "lead", "confidential", &["procurement"]), f.actor(&mut e, "buyer", "internal", &["procurement"]));
    f.mail("open", 1, "Selling the firm to Bolt", "Shall we meet on Monday to look at the offer?");
    f.mail("raised", 2, "Pay", "The managing director earns twice as much as last year.");
    // One past the top level is where a thread held for its mailbox's readers is.
    f.mail("held", 4, "Private", "My doctor wants to see me about the operation.");
    f.index();
    let monday = e.call(&buyer, "search", &json!({ "query": "meeting about the offer" }));
    assert_eq!(ids(&monday["passages"]), ["Email/open"], "{monday}");
    assert!(monday["passages"][0]["text"]["untrusted_text"].as_str().unwrap().contains("Monday"), "{monday}");
    // Its subject needs more than the thread does, so it's neither shown nor searched.
    assert_eq!(monday["passages"][0]["title"], json!({ "withheld": true }), "{monday}");
    assert_eq!(f.client().query_one("SELECT count(*) FROM sepia.message_passages WHERE about IS NOT NULL", &[]).unwrap().get::<_, i64>(0), 0);
    for query in ["Bolt", "selling the firm"] {
        assert!(!e.call(&buyer, "search", &json!({ "query": query })).to_string().contains("\"words\""), "{query}");
        assert!(!e.call(&buyer, "find", &json!({ "text": query })).to_string().contains("Email/open"), "{query}");
    }
    for query in ["managing director", "how much does the boss earn"] {
        assert_eq!(found(&mut e, &lead, "search", query).first().map(String::as_str), Some("Email/raised"), "{query}");
        assert!(!found(&mut e, &buyer, "search", query).contains(&"Email/raised".to_string()), "{query}");
        assert!(!e.call(&buyer, "find", &json!({ "text": query })).to_string().contains("Email/raised"), "{query}");
    }
    for query in ["doctor", "health problem and surgery"] {
        assert!(!found(&mut e, &lead, "search", query).contains(&"Email/held".to_string()), "{query}");
    }
    // Typing finds it by its words, and it's on the record.
    let typed = e.call(&buyer, "find", &json!({ "text": "Monday" }));
    assert!(typed.to_string().contains("Email/open"), "{typed}");
    let records: Vec<String> = f.client().query_one("SELECT records FROM sepia.audit ORDER BY id DESC LIMIT 1", &[]).unwrap().get(0);
    assert!(records.contains(&"Email/open".to_string()), "{records:?}");
}

#[test]
fn a_document_is_found_by_its_name_and_searched_on_its_own() {
    let f = Fixture::new("internal");
    let mut e = f.engine();
    let buyer = f.actor(&mut e, "buyer", "internal", &["procurement"]);
    keep(&mut e, &buyer, "Rahmenvertrag_Harzfeld", "internal", &["Supplier/s1"], "Der Vertrag endet zum Quartal.");
    keep(&mut e, &buyer, "Preisliste", "internal", &[], "Der Vertrag nennt keine Preise.");
    // By its words as soon as it's kept, before anything is embedded, and typing a part of its name is enough.
    assert_eq!(found(&mut e, &buyer, "search_documents", "Quartal"), ["Rahmenvertrag_Harzfeld"]);
    let typed = e.call(&buyer, "find", &json!({ "text": "ahmenver" }));
    assert_eq!(typed["groups"][0]["found"][0]["document_id"], "Rahmenvertrag_Harzfeld", "{typed}");
    f.index();
    let one = e.call(&buyer, "search_documents", &json!({ "query": "Vertrag", "document": "Document/Preisliste" }));
    assert_eq!(ids(&one["hits"]), ["Preisliste"], "{one}");
    // On one record, only what's linked to it.
    let on = e.call(&buyer, "search_documents", &json!({ "query": "Vertrag", "object": "Supplier/s1" }));
    assert_eq!(ids(&on["hits"]), ["Rahmenvertrag_Harzfeld"], "{on}");
    // Asked about one type, a search gives that type's records alone.
    let typed = e.call(&buyer, "search", &json!({ "query": "Harzfeld", "type": "Supplier" }));
    assert!(typed.get("passages").is_none() && typed["results"][0]["object"] == "Supplier/s1", "{typed}");
}
