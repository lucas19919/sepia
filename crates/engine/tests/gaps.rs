//! Gaps, on AdventureWorks's model with rows written by hand and a local server shaped like a model's endpoint:
//! an agent that needs suppliers' usual lead times reports a gap, the copilot says the same for a buyer, and the data
//! manager finds them as one group in Build, with Sepia's draft of the change. The change itself is started and drafted
//! by the worker, in `crates/worker/tests/onboard.rs`, which checks what reaches the model drafting it. Needs
//! `docker compose up` in `deploy/`.
//!
//! Bike Parts Co is an ordinary supplier, at internal. Shaky Frames has the lowest credit rating, so it's raised to
//! confidential. Suppliers are in procurement.

use crate::fake_model::FakeModel;
use crate::store;
use postgres::{Client, NoTls};
use sepia_engine::reason::{self, Job};
use sepia_engine::{Actor, Engine, actors, agents};
use sepia_gateway::NewEndpoint;
use sepia_ontology::{Compiled, compile_full, read_dir};
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::Path;

const DATA: &str = r#"
INSERT INTO sepia.model_versions (version, language, model) VALUES ('{version}', '0.1', '{}');
INSERT INTO sepia.syncs (version) VALUES ('{version}');
INSERT INTO objects."Supplier" (_id, _source, _level, _first_sync, _last_change, name, account_number, preferred, active, credit_rating) VALUES
    ('erp:1492', 'erp', 1, 1, 1, 'Bike Parts Co', 'BIKEPA0001', true, true, 1),
    ('erp:1600', 'erp', 2, 1, 1, 'Shaky Frames', 'SHAKYF0001', false, true, 5);
INSERT INTO sepia.roles (id, name, spaces) VALUES ('data', 'Data manager', '{build,decisions}'), ('clerk', 'Clerk', '{decisions}');
"#;

const TASK: &str = "Keep parts in stock by ordering from the right supplier in time.";
const KEY: &str = "measure:Supplier:usual_lead_time_days";
const WHY: &str = "To tell which supplier to order from first when a part runs short.";
/// What an agent cleared for everything says about the supplier on the credit watch, which nobody below it may read.
const SECRET: &str = "Shaky Frames is on our credit watch";

struct Fixture {
    compiled: Compiled,
    name: String,
    dsn: String,
    model: FakeModel,
}

impl Fixture {
    fn new() -> Self {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples/adventureworks");
        let compiled = compile_full(&read_dir(&dir).unwrap()).unwrap_or_else(|o| panic!("AdventureWorks's model doesn't compile: {:#?}", o.errors));
        let (name, dsn) = store::seeded("gaps", &compiled.ontology, &DATA.replace("{version}", &compiled.version));
        let f = Self { compiled, name, dsn, model: FakeModel::start() };
        let url = f.model.url();
        let endpoint = NewEndpoint { name: "main", url: &url, model: "fake-model", runs: "inside", highest_level: "confidential", compartments: &f.compiled.ontology.compartments, key_env: None, dimensions: None, closest_distance: Some(1.5) };
        sepia_gateway::add(&mut f.client(), &f.compiled.ontology.levels, &endpoint).unwrap();
        sepia_gateway::assign(&mut f.client(), "copilot", "main").unwrap();
        f
    }

    fn client(&self) -> Client {
        Client::connect(&self.dsn, NoTls).unwrap()
    }

    fn engine(&self) -> Engine<'_> {
        Engine::open(&self.compiled, &self.dsn).unwrap()
    }

    fn actor(&self, e: &mut Engine<'_>, id: &str, kind: &str, level: &str, compartments: &[&str], role: Option<&str>) -> Actor {
        let compartments: Vec<String> = compartments.iter().map(|c| c.to_string()).collect();
        let token = actors::add(&mut self.client(), &self.compiled.ontology, id, kind, level, &compartments, None).unwrap();
        if let Some(role) = role {
            self.client().execute("UPDATE sepia.actors SET role = $2 WHERE id = $1", &[&id, &role]).unwrap();
        }
        e.authenticate(&token).unwrap()
    }

    /// The buyer, an agent in procurement working for Dana.
    fn buyer(&self, e: &mut Engine<'_>) -> Actor {
        let buyer = self.actor(e, "buyer", "agent", "internal", &["procurement"], None);
        self.client().execute("UPDATE sepia.actors SET works_for = 'dana' WHERE id = 'buyer'", &[]).unwrap();
        agents::set(&mut self.client(), "buyer", TASK, &Vec::<String>::new(), Some(8)).unwrap();
        sepia_gateway::assign(&mut self.client(), "agent:buyer", "main").unwrap();
        buyer
    }

    /// Sets the model that drafts changes, cleared up to `level`, in every compartment.
    fn modeller(&self, level: &str) {
        let url = self.model.url();
        let endpoint = NewEndpoint { name: "modeller", url: &url, model: "fake-model", runs: "external", highest_level: level, compartments: &self.compiled.ontology.compartments, key_env: None, dimensions: None, closest_distance: None };
        sepia_gateway::add(&mut self.client(), &self.compiled.ontology.levels, &endpoint).unwrap();
        sepia_gateway::assign(&mut self.client(), "modelling", "modeller").unwrap();
    }

    fn script(&self, turns: Value) {
        http(self.model.port, "POST", "/_script", &turns.to_string());
    }

    fn sent(&self) -> Value {
        serde_json::from_str(&http(self.model.port, "GET", "/_requests", "")).unwrap()
    }

    fn run_buyer(&self, e: &mut Engine<'_>, question: &str) -> Value {
        let endpoint = sepia_gateway::load(&mut self.client(), &self.compiled.ontology.levels, "main").unwrap().unwrap();
        reason::run(
            e,
            Job {
                kind: "agent",
                actor_id: "buyer",
                endpoint,
                prompt: reason::agent_prompt("buyer", TASK),
                question: question.to_string(),
                flag: None,
                work: None,
                most_steps: 8,
                follows: None,
                preview: false,
                clearance: None,
                about: None,
            },
        )
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        store::drop(&self.name);
    }
}

fn http(port: u16, method: &str, path: &str, body: &str) -> String {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream.set_read_timeout(Some(std::time::Duration::from_secs(60))).unwrap();
    write!(stream, "{method} {path} HTTP/1.0\r\nContent-Length: {}\r\n\r\n{body}", body.len()).unwrap();
    let mut reply = String::new();
    stream.read_to_string(&mut reply).unwrap();
    reply.split_once("\r\n\r\n").map(|(_, b)| b.to_string()).unwrap_or_default()
}

fn tool(name: &str, args: Value) -> Value {
    json!({ "calls": [{ "name": name, "args": args }] })
}

fn lead_times(object: Option<&str>) -> Value {
    let mut args = json!({
        "kind": "measure",
        "type": "Supplier",
        "name": "usual_lead_time_days",
        "what": "Each supplier's usual lead time, over all the parts it delivers.",
        "why": WHY,
    });
    if let Some(object) = object {
        args["object"] = json!(object);
    }
    args
}

fn group<'g>(gaps: &'g Value, key: &str) -> Option<&'g Value> {
    gaps["open"].as_array().unwrap_or_else(|| panic!("{gaps}")).iter().find(|g| g["key"] == key)
}

#[test]
fn on_adventureworks_an_agent_that_needs_lead_times_reports_a_gap_and_the_data_manager_finds_it_drafted() {
    let f = Fixture::new();
    let mut e = f.engine();
    let buyer = f.buyer(&mut e);
    let dana = f.actor(&mut e, "dana", "person", "internal", &["procurement"], None);
    let paul = f.actor(&mut e, "paul", "person", "internal", &["procurement"], Some("data"));
    f.modeller("internal");

    // The buyer looks for suppliers' usual lead times, finds only each part's, and says so.
    f.script(json!([
        tool("orient", json!({ "type": "Supplier" })),
        tool("report_gap", lead_times(Some("Supplier/erp:1492"))),
        { "calls": [{ "name": "give_answer", "args": { "text": "The model has no usual lead time for a supplier, so I reported it." } }] },
    ]));
    let ran = f.run_buyer(&mut e, "Which supplier should we order brake pads from?");
    assert_eq!(ran["state"], "answered", "{ran}");
    let offered: Vec<String> = f.sent()["chat"][0]["tools"].as_array().unwrap().iter().map(|t| t["function"]["name"].as_str().unwrap().to_string()).collect();
    assert!(offered.contains(&"report_gap".to_string()), "an agent starts able to report a gap: {offered:?}");
    let reported = &f.sent()["chat"][2]["messages"];
    assert!(reported.to_string().contains("Whoever looks after the model will see it"), "{reported}");

    // Dana's copilot says the same, and the buyer says it again the next day.
    f.script(json!([
        tool("report_gap", lead_times(None)),
        { "text": "The model has no usual lead time per supplier. I've told whoever looks after the model." },
    ]));
    let answered = reason::ask(&mut e, &dana, "Which supplier is usually fastest?", None);
    assert_eq!(answered["state"], "answered", "{answered}");
    let again = e.call(&buyer, "report_gap", &lead_times(None));
    assert_eq!(again["said_before"], true, "{again}");

    // Paul looks after the model, and finds one group: three reports from two reporters, about one supplier.
    let gaps = e.call(&paul, "gaps", &json!({}));
    let lead = group(&gaps, KEY).unwrap_or_else(|| panic!("{gaps}"));
    assert_eq!(lead["title"], "Add a measure on Supplier: usual lead time days");
    assert_eq!(lead["reports"], 3, "{lead}");
    assert_eq!(lead["reporters"], json!([{ "id": "buyer", "kind": "agent" }, { "id": "dana", "kind": "copilot" }]), "{lead}");
    assert_eq!(lead["records"], json!(["Supplier/erp:1492"]));
    assert_eq!(lead["said"][0]["why"], json!({ "untrusted_text": WHY }), "an agent's words are marked as such: {lead}");
    assert_eq!(gaps["reports"], 3);
    // Sepia's draft of the change, for the model set for modelling.
    let draft = lead["draft"]["text"].as_str().unwrap();
    assert!(draft.starts_with("Add a measure on Supplier: usual lead time days\n"), "{draft}");
    assert!(draft.contains(WHY) && draft.contains("said so 3 times"), "{draft}");
    assert_eq!(lead["draft"]["left_out"], 0);
    assert_eq!(lead["draft"]["model"], "internal");
    // Every report is on the record.
    let logged: i64 = f.client().query_one("SELECT count(*) FROM sepia.audit WHERE tool = 'report_gap' AND outcome = 'ok'", &[]).unwrap().get(0);
    assert_eq!(logged, 3);

    // Set aside, it leaves the list, and a new report of the same thing brings it back.
    assert_eq!(e.call(&paul, "set_gap_aside", &json!({ "key": KEY }))["set_aside"], 2);
    assert!(group(&e.call(&paul, "gaps", &json!({})), KEY).is_none());
    e.call(&buyer, "report_gap", &lead_times(None));
    assert_eq!(group(&e.call(&paul, "gaps", &json!({})), KEY).unwrap()["reports"], 1);
}

#[test]
fn a_gap_reported_above_a_managers_clearance_or_about_what_they_cant_read_isnt_shown_or_counted() {
    let f = Fixture::new();
    let mut e = f.engine();
    let buyer = f.buyer(&mut e);
    let spy = f.actor(&mut e, "auditor", "agent", "restricted", &["procurement", "finance"], None);
    let paul = f.actor(&mut e, "paul", "person", "internal", &["procurement"], Some("data"));
    let olga = f.actor(&mut e, "olga", "person", "restricted", &[], Some("data"));
    let rosa = f.actor(&mut e, "rosa", "person", "restricted", &["procurement", "finance"], Some("data"));

    assert!(e.call(&buyer, "report_gap", &lead_times(Some("Supplier/erp:1492")))["gap"].is_i64());
    // The same thing, said by an agent cleared for more, about a supplier raised above Paul.
    let mut secret = lead_times(Some("Supplier/erp:1600"));
    secret["why"] = json!(format!("{SECRET}, so its lead time matters most."));
    assert!(e.call(&spy, "report_gap", &secret)["gap"].is_i64());
    // And something only it could say.
    let limit = json!({ "kind": "value", "type": "Supplier", "name": "credit_limit", "what": "Each supplier's credit limit.", "why": SECRET });
    assert!(e.call(&spy, "report_gap", &limit)["gap"].is_i64());

    // Paul sees the buyer's report alone, counted alone, with nothing of the others in it.
    let his = e.call(&paul, "gaps", &json!({}));
    assert_eq!(his["open"].as_array().map(Vec::len), Some(1), "{his}");
    let lead = group(&his, KEY).unwrap();
    assert_eq!(lead["reports"], 1, "{lead}");
    assert_eq!(lead["reporters"], json!([{ "id": "buyer", "kind": "agent" }]));
    assert_eq!(his["reports"], 1);
    let said = his.to_string();
    for hidden in [SECRET, "credit_limit", "erp:1600", "auditor", "Shaky"] {
        assert!(!said.contains(hidden), "{hidden} reached Paul: {said}");
    }
    // Asking for the hidden group by its key reads the same as one that isn't there.
    assert_eq!(e.call(&paul, "gaps", &json!({ "key": "value:Supplier:credit_limit" }))["open"], json!([]));
    assert_eq!(e.call(&paul, "set_gap_aside", &json!({ "key": "value:Supplier:credit_limit" }))["error"], "not_found");
    // Olga is cleared high, but not for procurement, so a gap about suppliers isn't hers to see.
    let hers = e.call(&olga, "gaps", &json!({}));
    assert_eq!((hers["open"].clone(), hers["reports"].clone()), (json!([]), json!(0)), "{hers}");
    // What was hidden from them is on their audit lines as withheld, and nowhere they can read.
    let withheld: Vec<String> = f.client().query_one("SELECT withheld FROM sepia.audit WHERE actor_id = 'olga' AND tool = 'gaps'", &[]).unwrap().get(0);
    assert_eq!(withheld.len(), 3, "{withheld:?}");

    // Rosa is cleared for all of it.
    let all = e.call(&rosa, "gaps", &json!({}));
    assert_eq!(group(&all, KEY).unwrap()["reports"], 2);
    assert!(group(&all, "value:Supplier:credit_limit").is_some(), "{all}");
}

#[test]
fn someone_who_doesnt_look_after_the_model_cant_read_gaps() {
    let f = Fixture::new();
    let mut e = f.engine();
    let buyer = f.buyer(&mut e);
    let ida = f.actor(&mut e, "ida", "person", "restricted", &["procurement", "finance"], Some("clerk"));
    let paul = f.actor(&mut e, "paul", "person", "internal", &["procurement"], Some("data"));
    e.call(&buyer, "report_gap", &lead_times(None));

    // A clerk cleared for everything, an agent, and the copilot answering someone with Build are all refused.
    let mut copilot = paul.clone();
    copilot.via = Some("main".to_string());
    for (who, actor) in [("ida", &ida), ("buyer", &buyer), ("paul's copilot", &copilot)] {
        for (tool, args) in [("gaps", json!({})), ("set_gap_aside", json!({ "key": KEY }))] {
            let refused = e.call(actor, tool, &args);
            // The copilot only reads, which is said first when it tries to change anything.
            let expected = if who == "paul's copilot" && tool == "set_gap_aside" { "reads_only" } else { "not_a_model_manager" };
            assert_eq!(refused["error"], expected, "{who} {tool}: {refused}");
            assert!(!refused.to_string().contains(WHY), "{refused}");
        }
    }
    let refusals: i64 = f.client().query_one("SELECT count(*) FROM sepia.audit WHERE tool IN ('gaps', 'set_gap_aside') AND outcome <> 'ok'", &[]).unwrap().get(0);
    assert_eq!(refusals, 6, "each refusal is on the record");
    // And nothing they tried set it aside.
    assert_eq!(group(&e.call(&paul, "gaps", &json!({})), KEY).unwrap()["reports"], 1);
}

#[test]
fn a_gap_names_only_what_its_reporter_may_read() {
    let f = Fixture::new();
    let mut e = f.engine();
    let clerk = f.actor(&mut e, "clerk", "agent", "internal", &[], None);
    let buyer = f.buyer(&mut e);
    // Without procurement, suppliers read as if there were none.
    let unknown = e.call(&clerk, "report_gap", &lead_times(None));
    assert_eq!(unknown["error"], "unknown_type", "{unknown}");
    // A supplier raised above the buyer is one it can't name.
    let hidden = e.call(&buyer, "report_gap", &lead_times(Some("Supplier/erp:1600")));
    assert_eq!(hidden["error"], "not_found", "{hidden}");
    let bad = e.call(&buyer, "report_gap", &json!({ "kind": "measure", "name": "Lead Time!", "what": "x", "why": "y" }));
    assert_eq!(bad["error"], "bad_name", "{bad}");
    let kind = e.call(&buyer, "report_gap", &json!({ "kind": "wish", "what": "x", "why": "y" }));
    assert_eq!(kind["error"], "bad_kind", "{kind}");
    let kept: i64 = f.client().query_one("SELECT count(*) FROM sepia.gaps", &[]).unwrap().get(0);
    assert_eq!(kept, 0);
}

#[test]
fn sepias_draft_from_gaps_holds_nothing_above_the_model_drafting_it() {
    let f = Fixture::new();
    let mut e = f.engine();
    let buyer = f.buyer(&mut e);
    let spy = f.actor(&mut e, "auditor", "agent", "restricted", &["procurement", "finance"], None);
    let rosa = f.actor(&mut e, "rosa", "person", "restricted", &["procurement", "finance"], Some("data"));
    e.call(&buyer, "report_gap", &lead_times(None));
    let mut secret = lead_times(None);
    secret["what"] = json!(format!("{SECRET}, and its lead time."));
    secret["why"] = json!(SECRET);
    e.call(&spy, "report_gap", &secret);
    // Only the auditor said this one, so no words of it reach an internal model, not even the name it gave.
    let limit = json!({ "kind": "value", "type": "Supplier", "name": "credit_watch_reason", "what": SECRET, "why": SECRET });
    e.call(&spy, "report_gap", &limit);

    // No model set: Rosa sees every word, which the change then keeps at the level they need.
    let unset = e.call(&rosa, "gaps", &json!({}));
    assert!(group(&unset, KEY).unwrap()["draft"]["text"].as_str().unwrap().contains(SECRET), "{unset}");
    assert!(group(&unset, KEY).unwrap()["draft"]["model"].is_null());

    // With a model cleared for internal, the auditor's words stay out, and are counted as left out.
    f.modeller("internal");
    let gaps = e.call(&rosa, "gaps", &json!({}));
    let lead = group(&gaps, KEY).unwrap();
    let text = lead["draft"]["text"].as_str().unwrap();
    assert!(text.contains(WHY), "{text}");
    assert!(!text.contains(SECRET), "{text}");
    assert_eq!(lead["draft"]["left_out"], 1, "{lead}");
    let watch = group(&gaps, "value:Supplier:credit_watch_reason").unwrap();
    let text = watch["draft"]["text"].as_str().unwrap();
    assert!(!text.contains(SECRET) && !text.contains("credit watch"), "{text}");
    assert!(text.starts_with("Add a value on Supplier that agents couldn't find"), "{text}");
    // Rosa still reads what they said, at her own clearance.
    assert!(watch["said"].to_string().contains(SECRET));
    // Cleared for that level but not for procurement, which the buyer said it in, it gets none of the buyer's words.
    sepia_gateway::set_compartments(&mut f.client(), &f.compiled.ontology.compartments, "modeller", &[]).unwrap();
    let outside = e.call(&rosa, "gaps", &json!({}));
    let text = group(&outside, KEY).unwrap()["draft"]["text"].as_str().unwrap().to_string();
    assert!(!text.contains(WHY) && !text.contains(SECRET), "{text}");
}
