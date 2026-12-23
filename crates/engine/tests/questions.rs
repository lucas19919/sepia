//! The model's example questions, at every clearance. Each question names the parts of the model that should
//! answer it, so this checks that an agent asking in plain words is led to them.
//!
//! A question passes when every part that clearance can reach is in the top results of `search_model`, or is
//! named as related to one of them. Nothing out of its reach may appear anywhere in the reply. What it can
//! reach comes from the model's catalog, so an action counts by whether it may run it. The rule was set before
//! the first run, and the questions come from the model, so neither is fitted to the search.
//!
//! It needs a store synced with the sample model, and works on a throwaway copy of it:
//! `cargo test -p sepia-engine --test all questions:: -- --ignored --nocapture`.

use postgres::{Client, NoTls};
use sepia_engine::{Actor, Engine, actors};
use sepia_ontology::check::Need;
use sepia_ontology::{Compiled, compile_full, read_dir};
use serde_json::{Value, json};
use std::collections::{BTreeSet, HashMap};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

// Both tests copy the store at once, so each copy needs a name of its own.
static NEXT: AtomicUsize = AtomicUsize::new(0);

const ADMIN: &str = "host=127.0.0.1 port=55440 user=sepia password=sepia-dev dbname=postgres";

struct Copy {
    name: String,
    dsn: String,
}

impl Copy {
    fn new() -> Self {
        let name = format!("sepia_questions_{}_{}", std::process::id(), NEXT.fetch_add(1, Ordering::SeqCst));
        let mut admin = Client::connect(ADMIN, NoTls).expect("the store isn't running: docker compose up in deploy/");
        admin.batch_execute(&format!("CREATE DATABASE {name} TEMPLATE sepia")).expect("nothing else may be connected to the store while it's copied");
        let dsn = format!("host=127.0.0.1 port=55440 user=sepia password=sepia-dev dbname={name}");
        // A store synced moments ago may not have its statistics yet, and without them the hand-written checks can take
        // a plan that runs for an hour.
        Client::connect(&dsn, NoTls).and_then(|mut copy| copy.batch_execute("ANALYZE")).expect("the copy can't be analysed");
        Self { dsn, name }
    }
}

impl Drop for Copy {
    fn drop(&mut self) {
        if let Ok(mut admin) = Client::connect(ADMIN, NoTls) {
            let _ = admin.batch_execute(&format!("DROP DATABASE IF EXISTS {} WITH (FORCE)", self.name));
        }
    }
}

fn sample() -> Compiled {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples/adventureworks");
    compile_full(&read_dir(&dir).unwrap()).unwrap_or_else(|o| panic!("{:#?}", o.errors))
}

/// A part's full name. A bare name belongs to the type the question sits on.
fn full_name(ty: &str, part: &str) -> String {
    if part.contains('.') { part.to_string() } else { format!("{ty}.{part}") }
}

fn need_of(entry: &Value, levels: &[String]) -> Need {
    let level = levels.iter().position(|l| Some(l.as_str()) == entry["requires"]["level"].as_str()).unwrap_or(0);
    let compartments: BTreeSet<String> = entry["requires"]["compartments"].as_array().unwrap().iter().map(|c| c.as_str().unwrap().to_string()).collect();
    Need { level, compartments }
}

#[test]
#[ignore = "needs a store synced with the sample model"]
fn each_question_finds_its_parts_at_every_clearance() {
    let copy = Copy::new();
    let compiled = sample();
    let mut engine = Engine::open(&compiled, &copy.dsn).unwrap();
    let mut client = Client::connect(&copy.dsn, NoTls).unwrap();
    let levels = compiled.ontology.levels.clone();
    let needs: HashMap<String, Need> = compiled.model["catalog"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| (e["name"].as_str().unwrap().to_string(), need_of(e, &levels)))
        .collect();

    let mut questions = Vec::new();
    for (ty, t) in &compiled.ontology.object_types {
        for test in &t.tests {
            questions.push((ty.clone(), test.question.clone(), test.uses.iter().map(|u| full_name(ty, u)).collect::<Vec<_>>()));
        }
    }
    assert!(!questions.is_empty());

    let cast: Vec<(&str, &str, Vec<&str>, Option<&str>)> = vec![
        ("viewer", "public", vec![], None),
        ("planner", "internal", vec![], None),
        ("buyer", "internal", vec!["procurement"], None),
        ("controller", "confidential", vec!["procurement", "finance"], None),
        ("capped", "confidential", vec!["procurement", "finance"], Some("internal")),
    ];
    let mut failures = Vec::new();
    let (mut parts_wanted, mut parts_direct, mut parts_found) = (0, 0, 0);
    let (mut reply_bytes, mut replies, mut slowest) = (0, 0, 0.0f64);
    for (id, level, compartments, limit) in cast {
        let held: Vec<String> = compartments.iter().map(|c| c.to_string()).collect();
        let token = actors::add(&mut client, &compiled.ontology, id, "agent", level, &held, limit).unwrap();
        let actor: Actor = engine.authenticate(&token).unwrap();
        println!("\n{id}");
        for (ty, question, uses) in &questions {
            let started = Instant::now();
            let reply = engine.call(&actor, "search_model", &json!({ "query": question }));
            slowest = slowest.max(started.elapsed().as_secs_f64() * 1000.0);
            reply_bytes += reply.to_string().len();
            replies += 1;
            let results = reply["results"].as_array().unwrap_or_else(|| panic!("{reply}"));
            let direct: Vec<String> = results.iter().map(|r| r["name"].as_str().unwrap().to_string()).collect();
            let related: Vec<String> = results.iter().flat_map(|r| r["related"].as_array().cloned().unwrap_or_default()).map(|n| n.as_str().unwrap().to_string()).collect();

            // Nothing above this clearance appears anywhere.
            for name in direct.iter().chain(&related) {
                let need = needs.get(name).unwrap_or_else(|| panic!("{name} isn't in the catalog"));
                assert!(actor.clearance.covers(need), "{id} was shown {name}, which it can't read, for: {question}");
            }
            let members: Vec<String> = results
                .iter()
                .flat_map(|r| r["members"].as_array().cloned().unwrap_or_default())
                .map(|m| m["name"].as_str().unwrap().to_string())
                .collect();
            for result in results.iter().filter(|r| r["kind"] == "object_type") {
                let owner = result["name"].as_str().unwrap();
                for member in &members {
                    if let Some(need) = needs.get(&format!("{owner}.{member}")) {
                        assert!(actor.clearance.covers(need), "{id} was shown {owner}.{member}, which it can't read");
                    }
                }
            }

            let readable: Vec<&String> = uses.iter().filter(|u| actor.clearance.covers(needs.get(*u).unwrap_or_else(|| panic!("{u} isn't in the catalog")))).collect();
            let missing: Vec<&String> = readable.iter().filter(|u| !direct.contains(u) && !related.contains(u)).copied().collect();
            let direct_hits = readable.iter().filter(|u| direct.contains(u)).count();
            parts_wanted += readable.len();
            parts_direct += direct_hits;
            parts_found += readable.len() - missing.len();
            let verdict = if missing.is_empty() { "pass" } else { "FAIL" };
            println!("  {verdict} {ty}: {question} ({} of {} direct, {} withheld by clearance)", direct_hits, readable.len(), uses.len() - readable.len());
            if !missing.is_empty() {
                println!("       missing {missing:?}\n       got {direct:?}");
                failures.push(format!("{id}: {question}: missing {missing:?}"));
            }
        }
    }
    println!("\n{parts_found} of {parts_wanted} parts found, {parts_direct} of them directly in the results");
    let whole = compiled.model["catalog"].to_string().len();
    println!("a reply averages {} bytes, and the whole catalog is {whole}. The slowest took {slowest:.0} ms.", reply_bytes / replies);
    assert!(failures.is_empty(), "{failures:#?}");
}

#[test]
#[ignore = "needs a store synced with the sample model"]
fn records_are_found_by_meaning_on_the_real_data() {
    let copy = Copy::new();
    let compiled = sample();
    let mut engine = Engine::open(&compiled, &copy.dsn).unwrap();
    let mut client = Client::connect(&copy.dsn, NoTls).unwrap();
    let mut actor = |engine: &mut Engine<'_>, id: &str, level: &str, compartments: &[&str]| -> Actor {
        let held: Vec<String> = compartments.iter().map(|c| c.to_string()).collect();
        let token = actors::add(&mut client, &compiled.ontology, id, "agent", level, &held, None).unwrap();
        engine.authenticate(&token).unwrap()
    };
    let (viewer, buyer, controller) = (
        actor(&mut engine, "viewer", "public", &[]),
        actor(&mut engine, "buyer", "internal", &["procurement"]),
        actor(&mut engine, "controller", "confidential", &["procurement", "finance"]),
    );
    let titles = |engine: &mut Engine<'_>, who: &Actor, query: &str| -> Vec<String> {
        let started = Instant::now();
        let reply = engine.call(who, "search", &json!({ "query": query }));
        let results = reply["results"].as_array().unwrap_or_else(|| panic!("{reply}"));
        let titles: Vec<String> = results.iter().map(|r| r["title"].as_str().unwrap_or_default().to_string()).collect();
        println!("{query:30} {:>5.0} ms  {:?}", started.elapsed().as_secs_f64() * 1000.0, titles.iter().take(4).collect::<Vec<_>>());
        titles
    };
    // By meaning, with no word in common, in English and German. Short German nouns are hit and miss with
    // this small model: `Reifen` and `Kette` don't find tires and chains.
    assert!(titles(&mut engine, &viewer, "brakes for a bicycle").iter().take(5).any(|t| t.to_lowercase().contains("brake")));
    assert!(titles(&mut engine, &viewer, "head protection for cyclists").iter().take(5).any(|t| t.to_lowercase().contains("helmet")));
    assert!(titles(&mut engine, &viewer, "Handschuhe").iter().take(5).any(|t| t.to_lowercase().contains("glove")));
    assert!(titles(&mut engine, &viewer, "Trinkflasche").iter().take(5).any(|t| t.to_lowercase().contains("bottle")));
    // By an exact number.
    assert_eq!(titles(&mut engine, &viewer, "AR-5381")[0], "Adjustable Race");
    // A supplier on the watch list is only found by whoever may see it.
    let raised = "Merit Bikes";
    assert!(!titles(&mut engine, &buyer, raised).iter().any(|t| t == raised));
    assert!(titles(&mut engine, &controller, raised).iter().any(|t| t == raised));
    // A type out of reach isn't found at all.
    assert!(!titles(&mut engine, &viewer, "Australia Bike Retailer").iter().any(|t| t == "Australia Bike Retailer"));
    assert!(titles(&mut engine, &buyer, "Australia Bike Retailer").iter().any(|t| t == "Australia Bike Retailer"));
}
