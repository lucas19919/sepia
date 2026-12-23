//! Value, on the unseen sample's model: an agent that sends reminders for overdue
//! invoices, with a 20% holdout, and days to get paid for the invoices it reminded against those it left alone, with a
//! baseline from before Sepia, every figure with the read that gives it again. Time is moved by writing the store's
//! dates back, as the other suites do. The guard's cases are here too: a clerk cleared for less counts nothing above
//! them in any group, the baseline or what's at stake, and a rule's `value` they can't read isn't shown, summed or
//! ranked by for them. Needs `docker compose up` in `deploy/`.
//!
//! Nord is in industry and Main is a key account, which is confidential, and so are its invoices. Each has invoices
//! overdue for 90 days, and each paid invoices before Sepia first read the order system: Nord's in 90 days and Main's
//! in 150.

use crate::fake_model::FakeModel;
use crate::store;
use postgres::{Client, NoTls};
use sepia_engine::{Actor, Engine, actors, agents};
use sepia_gateway::NewEndpoint;
use sepia_ontology::{Compiled, Inputs, compile_full};
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::net::TcpStream;

/// How many overdue invoices each customer has.
const NORD_OVERDUE: usize = 40;
const MAIN_OVERDUE: usize = 6;

fn data() -> String {
    let mut sql = String::from(
        r#"
INSERT INTO sepia.model_versions (version, language, model) VALUES ('{version}', '0.1', '{}');
INSERT INTO sepia.syncs (version) VALUES ('{version}');
INSERT INTO objects."Customer" (_id, _source, _level, _first_sync, _last_change, customer_number, name, city, country, payment_terms_days, blocked, contact_email, segment) VALUES
    ('erp:1', 'erp', 1, 1, 1, '1', 'Nord Metall GmbH', 'Hamburg', 'DE', 30, false, 'ap@nord.example', 'industry'),
    ('erp:2', 'erp', 2, 1, 1, '2', 'Main Logistik AG', 'Koeln', 'DE', 30, false, 'ap@main.example', 'key_accounts');
"#,
    );
    // Overdue ones, dated in `moved`, and ones paid before Sepia.
    let mut invoices = Vec::new();
    let mut links = Vec::new();
    let mut add = |id: String, level: i32, customer: &str, paid: bool| {
        let paid_amount = if paid { "1000.00" } else { "0.00" };
        invoices.push(format!("('{id}', 'erp', {level}, 1, 1, '{id}', '2026-01-01', '2026-01-31', 1000.00, 'EUR', {paid_amount}, 'EUR', 'EUR', 0, false, NULL)"));
        links.push(format!("('Invoice', 'customer', '{id}', 'Customer', '{customer}')"));
    };
    for i in 0..NORD_OVERDUE {
        add(format!("erp:1{i:03}"), 1, "erp:1", false);
    }
    for i in 0..MAIN_OVERDUE {
        add(format!("erp:2{i:03}"), 2, "erp:2", false);
    }
    for i in 0..10 {
        add(format!("erp:3{i:03}"), 1, "erp:1", true);
    }
    for i in 0..3 {
        add(format!("erp:4{i:03}"), 2, "erp:2", true);
    }
    sql.push_str(&format!(
        "INSERT INTO objects.\"Invoice\" (_id, _source, _level, _first_sync, _last_change, invoice_number, invoiced_on, due_date, amount__amount, amount__currency, paid__amount, paid__currency, currency, dunning_level, cancelled, paid_on) VALUES\n{};\n",
        invoices.join(",\n")
    ));
    sql.push_str(&format!("INSERT INTO sepia.links (from_type, link, from_id, to_type, to_id) VALUES\n{};\n", links.join(",\n")));
    sql
}

/// The dates, from today: Sepia first read the order system 150 days ago. The overdue invoices were issued 120 days
/// ago and fell due 90 days ago. Of those paid before Sepia, Nord's were issued 300 days ago and Main's 330.
const DATED: &str = r#"
UPDATE sepia.syncs SET started_at = now() - interval '150 days';
UPDATE objects."Invoice" SET invoiced_on = CURRENT_DATE - 120, due_date = CURRENT_DATE - 90 WHERE paid__amount = 0;
UPDATE objects."Invoice" SET invoiced_on = CURRENT_DATE - 300, due_date = CURRENT_DATE - 270, paid_on = CURRENT_DATE - 210 WHERE _id LIKE 'erp:3%';
UPDATE objects."Invoice" SET invoiced_on = CURRENT_DATE - 330, due_date = CURRENT_DATE - 300, paid_on = CURRENT_DATE - 180 WHERE _id LIKE 'erp:4%';
"#;

struct Fixture {
    compiled: Compiled,
    name: String,
    dsn: String,
    #[allow(dead_code)]
    model_server: FakeModel,
    port: u64,
}

impl Fixture {
    fn new() -> Self {
        Self::on(&unseen())
    }

    fn on(model: &str) -> Self {
        let mail = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../samples/unseen/model/connectors/mail.yaml")).unwrap();
        let compiled = compile_full(&Inputs { ontology: model.to_string(), bindings: None, connectors: vec![("mail".to_string(), mail)] })
            .unwrap_or_else(|outcome| panic!("the model doesn't compile: {:#?}", outcome.errors));
        let (name, dsn) = store::seeded("value", &compiled.ontology, &data().replace("{version}", &compiled.version));
        let model_server = FakeModel::start();
        let port = model_server.port as u64;
        let f = Self { compiled, name, dsn, model_server, port };
        f.client().batch_execute(DATED).unwrap();
        let url = format!("http://127.0.0.1:{port}/v1");
        let endpoint = NewEndpoint { name: "main", url: &url, model: "fake-model", runs: "inside", highest_level: "confidential", compartments: &f.compiled.ontology.compartments, key_env: None, dimensions: None, closest_distance: Some(1.5) };
        sepia_gateway::add(&mut f.client(), &f.compiled.ontology.levels, &endpoint).unwrap();
        f
    }

    fn client(&self) -> Client {
        Client::connect(&self.dsn, NoTls).unwrap()
    }

    fn engine(&self) -> Engine<'_> {
        Engine::open(&self.compiled, &self.dsn).unwrap()
    }

    fn actor(&self, e: &mut Engine<'_>, id: &str, kind: &str, level: &str) -> Actor {
        let token = actors::add(&mut self.client(), &self.compiled.ontology, id, kind, level, &["finance".to_string()], None).unwrap();
        e.authenticate(&token).unwrap()
    }

    fn refreshed(&self) {
        let checker = sepia_ontology::check::Checker::new(&self.compiled.ontology, None, &self.compiled.profiles);
        checker.run();
        sepia_actions::flags::refresh(&mut self.client(), &self.compiled, &checker, None).unwrap();
    }

    fn script(&self, turns: Value) {
        let body = turns.to_string();
        let mut stream = TcpStream::connect(("127.0.0.1", self.port as u16)).unwrap();
        stream.set_read_timeout(Some(std::time::Duration::from_secs(60))).unwrap();
        write!(stream, "POST /_script HTTP/1.0\r\nContent-Length: {}\r\n\r\n{body}", body.len()).unwrap();
        let mut reply = String::new();
        stream.read_to_string(&mut reply).unwrap();
    }

    fn ids(&self, sql: &str) -> Vec<String> {
        let mut out: Vec<String> = self.client().query(sql, &[]).unwrap().iter().map(|r| r.get(0)).collect();
        out.sort();
        out
    }

    fn count(&self, sql: &str) -> i64 {
        self.client().query_one(sql, &[]).unwrap().get(0)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        store::drop(&self.name);
    }
}

fn unseen() -> String {
    std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../samples/unseen/model/ontology.yaml")).unwrap()
}

/// The agent, the finance senior it works for, and a clerk cleared for less. The agent handles overdue invoices and
/// leaves 20% of them alone.
struct People {
    senior: Actor,
    clerk: Actor,
}

fn set_up(f: &Fixture, e: &mut Engine<'_>) -> People {
    let senior = f.actor(e, "ida", "person", "confidential");
    let clerk = f.actor(e, "tom", "person", "internal");
    f.actor(e, "chaser", "agent", "confidential");
    agents::set(&mut f.client(), "chaser", "Send a reminder for each overdue invoice, unless one went this week.", &["Invoice.overdue".to_string()], Some(6)).unwrap();
    f.client().batch_execute("UPDATE sepia.actors SET works_for = 'ida' WHERE id = 'chaser'").unwrap();
    sepia_gateway::assign(&mut f.client(), "agent:chaser", "main").unwrap();
    let set = agents::update(e, &senior, "chaser", &json!({ "holdout": { "share": 0.2, "measure": "Invoice.days_to_get_paid" } }));
    assert_eq!(set["changed"], "chaser", "{set}");
    f.refreshed();
    People { senior, clerk }
}

/// Runs the agent until it has nothing due, sending a reminder for each invoice it takes. Its sessions run in the
/// order its list gives them, so each round's script is written after it has looked, which it does while it may
/// spend nothing.
fn work_through(f: &Fixture, e: &mut Engine<'_>) {
    for _ in 0..20 {
        f.client().batch_execute("UPDATE sepia.agents SET most_spend_per_month = 0").unwrap();
        agents::run_once(e);
        let due = f.ids_in_order("SELECT object FROM sepia.agent_work WHERE agent = 'chaser' AND state = 'due' ORDER BY due_at, id LIMIT 10");
        if due.is_empty() {
            return;
        }
        let mut turns = Vec::new();
        for object in &due {
            turns.push(json!({ "calls": [{ "name": "run_action", "args": { "object": object, "action": "send_reminder", "reason": "It's overdue and no reminder went this week.", "key": format!("remind-{object}") } }] }));
            turns.push(json!({ "text": "Sent a reminder." }));
        }
        f.script(json!(turns));
        f.client().batch_execute("UPDATE sepia.agents SET most_spend_per_month = NULL").unwrap();
        let report = agents::run_once(e);
        let handled = report["handled"].as_array().unwrap();
        assert_eq!(handled.len(), due.len(), "{report}");
        assert!(handled.iter().all(|h| h["state"] == "answered"), "{report}");
    }
    panic!("the agent never finished its list");
}

impl Fixture {
    fn ids_in_order(&self, sql: &str) -> Vec<String> {
        self.client().query(sql, &[]).unwrap().iter().map(|r| r.get(0)).collect()
    }
}

fn near(value: &Value, expected: f64) -> bool {
    value.as_f64().is_some_and(|v| (v - expected).abs() < 0.01)
}

fn ids_of(figure: &Value) -> Vec<String> {
    let mut ids: Vec<String> = figure["ids"].as_array().unwrap().iter().map(|i| i.as_str().unwrap().to_string()).collect();
    ids.sort();
    ids
}

/// Moves time on 60 days: the agent's work happened then, and since, the invoices it reminded were paid 75 days after
/// they were issued and those it left alone 100 days after. Main's were paid 110 days after, whichever group.
const PAID: &str = r#"
UPDATE sepia.runs SET created_at = created_at - interval '60 days', finished_at = finished_at - interval '60 days';
UPDATE sepia.holdouts SET chosen_at = chosen_at - interval '60 days';
UPDATE objects."Invoice" i SET paid__amount = amount__amount, paid_on = invoiced_on + 75
  FROM sepia.holdouts h WHERE h.agent = 'chaser' AND h.object_id = i._id AND NOT h.held_out AND i._id LIKE 'erp:1%';
UPDATE objects."Invoice" i SET paid__amount = amount__amount, paid_on = invoiced_on + 100
  FROM sepia.holdouts h WHERE h.agent = 'chaser' AND h.object_id = i._id AND h.held_out AND i._id LIKE 'erp:1%';
UPDATE objects."Invoice" SET paid__amount = amount__amount, paid_on = invoiced_on + 110 WHERE _id LIKE 'erp:2%';
"#;

/// The done test: reminders sent by an agent to 80% of overdue invoices, against a 20% holdout, show days to get paid
/// for each group, against a baseline from before Sepia, with every figure cited.
#[test]
fn days_to_get_paid_shows_for_reminded_invoices_against_a_holdout_every_figure_cited() {
    let f = Fixture::new();
    let mut e = f.engine();
    let p = set_up(&f, &mut e);
    work_through(&f, &mut e);

    // Every overdue invoice it met fell in one group, chosen at random, and about a fifth were left alone.
    let met = f.count("SELECT count(DISTINCT object_id) FROM sepia.holdouts WHERE agent = 'chaser'");
    assert_eq!(met as usize, NORD_OVERDUE + MAIN_OVERDUE);
    let left: Vec<String> = f.ids("SELECT object_type || '/' || object_id FROM sepia.holdouts WHERE agent = 'chaser' AND held_out");
    let worked: Vec<String> = f.ids("SELECT object_type || '/' || object_id FROM sepia.holdouts WHERE agent = 'chaser' AND NOT held_out");
    assert!(!left.is_empty() && left.len() < worked.len(), "{} left alone of {met}", left.len());
    assert_eq!(f.count("SELECT count(*) FROM sepia.holdouts WHERE share <> 0.2"), 0, "each row says the share it was chosen at");

    // The agent sent a reminder for every invoice it worked, and none for one it left alone.
    let reminded = f.ids("SELECT object_type || '/' || object_id FROM sepia.runs WHERE actor_id = 'chaser' AND action = 'send_reminder'");
    assert_eq!(reminded, worked);
    // Nor can it act on one it left alone, however it comes to it.
    let agent = actors::current(&mut f.client(), &f.compiled.ontology, "chaser").unwrap();
    let tried = e.call(&agent, "run_action", &json!({ "object": left[0], "action": "send_reminder", "reason": "It's overdue.", "key": "sneaky" }));
    assert_eq!(tried["error"], "left_to_people", "{tried}");
    // A held-out invoice's work went where it would have without the agent: to nobody yet, so it waits in Decisions,
    // with a note on its thread saying why.
    for object in &left {
        let owner: Option<String> = f.client().query_one("SELECT owner FROM sepia.work_items WHERE object = $1", &[object]).unwrap().get(0);
        assert_eq!(owner, None, "{object}");
    }
    let noted = f.count(&format!("SELECT count(*) FROM sepia.work_events e JOIN sepia.work_items w ON w.id = e.item_id WHERE e.kind = 'note' AND e.text LIKE 'Held out:%' AND w.object = '{}'", left[0]));
    assert_eq!(noted, 1);
    let queue = e.call(&p.senior, "decisions", &json!({ "kind": "handle", "limit": 200 }));
    let waiting: Vec<&str> = queue["choices"].as_array().unwrap().iter().filter_map(|c| c["object"].as_str()).collect();
    assert!(left.iter().all(|o| waiting.contains(&o.as_str())), "{queue}");

    // What's at stake on each group: the rule's value, an invoice's outstanding amount, before anything's paid.
    let before = e.call(&p.senior, "value", &json!({}));
    let chaser = &before["measures"][0]["agents"][0];
    assert_eq!(chaser["worked"]["at_stake"][0]["rule"], "Invoice.overdue", "{before}");
    assert!(near(&chaser["worked"]["at_stake"][0]["total"][0]["amount"], 1000.0 * worked.len() as f64), "{chaser}");

    // Time moves on, and the invoices get paid.
    f.client().batch_execute(PAID).unwrap();
    let answer = e.call(&p.senior, "value", &json!({}));
    assert_eq!(answer["counts_only_what_you_may_read"], true, "{answer}");
    let measure = &answer["measures"][0];
    assert_eq!(measure["measure"], "Invoice.days_to_get_paid", "{answer}");
    assert_eq!(measure["unit"], "days");
    assert_eq!(measure["dated_by"], "paid_on");
    let chaser = &measure["agents"][0];
    assert_eq!(chaser["agent"], "chaser");
    assert!(near(&chaser["share"], 0.2));
    // Days to get paid for each group. Main's are in both groups, paid in 110 days.
    let main_in = |group: &[String]| group.iter().filter(|o| o.starts_with("Invoice/erp:2")).count() as f64;
    let nord_in = |group: &[String]| group.len() as f64 - main_in(group);
    let expect = |group: &[String], days: f64| (nord_in(group) * days + main_in(group) * 110.0) / group.len() as f64;
    assert!(near(&chaser["worked"]["value"], expect(&worked, 75.0)), "{chaser}");
    assert!(near(&chaser["held_out"]["value"], expect(&left, 100.0)), "{chaser}");
    assert_eq!(chaser["worked"]["count"], worked.len());
    assert_eq!(chaser["held_out"]["count"], left.len());
    assert!(near(&chaser["effect"], expect(&worked, 75.0) - expect(&left, 100.0)), "{chaser}");
    assert!(chaser["since"].is_string(), "{chaser}");
    // Each group's records are exactly those it's worked out over, so it opens as a set.
    let ids = |group: &[String]| group.iter().map(|o| o.trim_start_matches("Invoice/").to_string()).collect::<Vec<_>>();
    assert_eq!(ids_of(&chaser["worked"]), ids(&worked));
    assert_eq!(ids_of(&chaser["held_out"]), ids(&left));
    // Nothing's still at stake once everything's paid.
    assert!(near(&chaser["held_out"]["at_stake"][0]["total"][0]["amount"], 0.0), "{chaser}");

    // The baseline, by the day each was paid, before Sepia first read the order system: Nord's in 90 days and Main's
    // in 150. Since, everything paid in the store.
    let baseline = &measure["baseline"];
    assert!(near(&baseline["before"]["value"], (10.0 * 90.0 + 3.0 * 150.0) / 13.0), "{baseline}");
    assert_eq!(baseline["before"]["count"], 13);
    assert_eq!(baseline["since"]["count"], (NORD_OVERDUE + MAIN_OVERDUE) as i64);
    // Its records open as a set too.
    let opened = e.call(&p.senior, "query", &json!({ "type": "Invoice", "filter": baseline["before"]["set"], "limit": 50 }));
    assert_eq!(opened["total"], 13, "{opened}");

    // Every figure says the read that gives it again, and giving it again gives the same.
    for figure in [&chaser["worked"], &chaser["held_out"], &baseline["before"], &baseline["since"]] {
        assert_eq!(figure["read"]["tool"], "value", "{figure}");
        let again = e.call(&p.senior, "value", &figure["read"]["args"]);
        assert_eq!(again["measures"][0]["measure"], "Invoice.days_to_get_paid", "{again}");
    }
    let again = e.call(&p.senior, "value", &chaser["worked"]["read"]["args"]);
    assert_eq!(again["measures"][0]["agents"][0]["worked"]["value"], chaser["worked"]["value"]);
    // And each read is on the record.
    assert!(f.count("SELECT count(*) FROM sepia.audit WHERE actor_id = 'ida' AND tool = 'value'") >= 4);
    // The clerk is shown the same agent, counted at their own clearance.
    let theirs = e.call(&p.clerk, "value", &json!({}));
    assert_eq!(theirs["measures"][0]["agents"][0]["agent"], "chaser", "{theirs}");
}

// The guard

/// A clerk cleared for less counts nothing above them: not in either group, the baseline or what's at stake, and the
/// holdout's records don't name one.
#[test]
fn value_and_its_groups_count_nothing_above_the_reader() {
    let f = Fixture::new();
    let mut e = f.engine();
    let p = set_up(&f, &mut e);
    work_through(&f, &mut e);
    let at_stake = e.call(&p.clerk, "value", &json!({}));
    f.client().batch_execute(PAID).unwrap();
    let theirs = e.call(&p.clerk, "value", &json!({}));
    let mine = e.call(&p.senior, "value", &json!({}));
    let (clerk, senior) = (&theirs["measures"][0], &mine["measures"][0]);
    let worked: Vec<String> = f.ids("SELECT object_id FROM sepia.holdouts WHERE agent = 'chaser' AND NOT held_out AND object_id LIKE 'erp:1%'");
    let left: Vec<String> = f.ids("SELECT object_id FROM sepia.holdouts WHERE agent = 'chaser' AND held_out AND object_id LIKE 'erp:1%'");
    // Only Nord's, in both groups, paid in 75 and 100 days.
    let chaser = &clerk["agents"][0];
    assert_eq!(ids_of(&chaser["worked"]), worked, "{chaser}");
    assert_eq!(ids_of(&chaser["held_out"]), left, "{chaser}");
    assert_eq!(chaser["worked"]["count"], worked.len());
    assert!(near(&chaser["worked"]["value"], 75.0) && near(&chaser["held_out"]["value"], 100.0), "{chaser}");
    assert!(near(&chaser["effect"], -25.0), "{chaser}");
    // The senior counts Main's as well.
    assert_eq!(senior["agents"][0]["worked"]["count"].as_i64().unwrap() + senior["agents"][0]["held_out"]["count"].as_i64().unwrap(), (NORD_OVERDUE + MAIN_OVERDUE) as i64);
    // The baseline: Nord's 10, in 90 days.
    assert_eq!(clerk["baseline"]["before"]["count"], 10);
    assert!(near(&clerk["baseline"]["before"]["value"], 90.0), "{clerk}");
    // What was at stake: only Nord's outstanding amounts.
    let stake = &at_stake["measures"][0]["agents"][0];
    let staked = stake["worked"]["at_stake"][0]["total"][0]["amount"].as_f64().unwrap() + stake["held_out"]["at_stake"][0]["total"][0]["amount"].as_f64().unwrap_or(0.0);
    assert!((staked - 1000.0 * NORD_OVERDUE as f64).abs() < 0.01, "{stake}");
    // Nothing in what they're given names Main or one of its invoices.
    for text in [theirs.to_string(), at_stake.to_string()] {
        assert!(!text.contains("erp:2") && !text.contains("Main"), "{text}");
    }
}

/// The unseen model with one more value on Invoice that only a finance senior may read, and the overdue rule saying
/// what's at stake by it.
fn with_a_secret_value() -> String {
    unseen()
        .replacen("        value: \"outstanding\"\n", "        value: \"recovery_estimate\"\n", 1)
        .replacen(
            "      paid_on:\n",
            "      recovery_estimate:\n        type: money\n        meaning: \"What we think we'll get back on it.\"\n      paid_on:\n",
            1,
        )
        .replacen(
            "      raise:\n        - from: customer\n      actions:\n",
            "      raise:\n        - from: customer\n      properties:\n        recovery_estimate: { level: confidential, compartments: [finance] }\n      actions:\n",
            1,
        )
}

#[test]
fn a_value_the_reader_cant_read_isnt_shown_summed_or_ranked_by() {
    let model = with_a_secret_value();
    assert!(model.contains("value: \"recovery_estimate\"") && model.contains("recovery_estimate: { level: confidential"), "the model didn't change");
    let f = Fixture::on(&model);
    f.client()
        .batch_execute("UPDATE objects.\"Invoice\" SET recovery_estimate__amount = 400 + (substring(_id from 6)::int % 7) * 100, recovery_estimate__currency = 'EUR'")
        .unwrap();
    let mut e = f.engine();
    let p = set_up(&f, &mut e);

    // The senior sees what's at stake on each signal, summed over them, and ranks their decisions by it. The work is
    // nobody's yet, so it waits in their Decisions.
    f.client().batch_execute("UPDATE sepia.work_items SET owner_kind = NULL, owner = NULL").unwrap();
    let flags = e.call(&p.senior, "flags", &json!({ "type": "Invoice", "rule": "overdue", "limit": 5 }));
    assert!(flags["flags"][0]["value"]["amount"].is_number() || flags["flags"][0]["value"]["amount"].is_string(), "{flags}");
    let counts = e.call(&p.senior, "flags", &json!({ "type": "Invoice", "counts": true }));
    assert!(counts["counts"][0]["value"][0]["amount"].as_f64().is_some(), "{counts}");
    let queue = e.call(&p.senior, "decisions", &json!({ "kind": "handle", "limit": 5 }));
    assert_eq!(queue["choices"][0]["stake"]["amount_from"], "Invoice.overdue", "{queue}");

    // The clerk sees the same signals with none of it: not on a signal, not summed, not ranked by, and not in value.
    let flags = e.call(&p.clerk, "flags", &json!({ "type": "Invoice", "rule": "overdue", "limit": 50 }));
    assert!(!flags["flags"].as_array().unwrap().is_empty(), "{flags}");
    assert!(flags["flags"].as_array().unwrap().iter().all(|f| f.get("value").is_none()), "{flags}");
    let counts = e.call(&p.clerk, "flags", &json!({ "type": "Invoice", "counts": true }));
    assert!(counts["counts"].as_array().unwrap().iter().all(|c| c.get("value").is_none()), "{counts}");
    let queue = e.call(&p.clerk, "decisions", &json!({ "kind": "handle", "limit": 50 }));
    let stakes: Vec<&Value> = queue["choices"].as_array().unwrap().iter().map(|c| &c["stake"]).collect();
    assert!(!stakes.is_empty() && stakes.iter().all(|s| s["amount_from"] != "Invoice.overdue"), "{queue}");
    work_through(&f, &mut e);
    let value = e.call(&p.clerk, "value", &json!({}));
    let chaser = &value["measures"][0]["agents"][0];
    assert!(chaser["worked"]["at_stake"].is_null() && chaser["held_out"]["at_stake"].is_null(), "{chaser}");
    assert!(!value.to_string().contains("recovery"), "{value}");
}
