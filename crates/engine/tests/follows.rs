//! What follows from a change is worked out for that change alone: levels, signals and what search finds. Here a few
//! hundred random changes are made to a small model with every way a rule can read another record, and after each one
//! working everything out again must find nothing left to do. Needs `docker compose up` in `deploy/`.

use crate::store;
use postgres::{Client, NoTls};
use sepia_ontology::check::Checker;
use sepia_ontology::{Compiled, Inputs, compile_full};
use sepia_schema::changes::{Changes, Mark};
use serde_json::{Value, json};

const MODEL: &str = r#"
language: "0.1"
levels: [public, internal, confidential, restricted]
object_types:
  Company:
    meaning: "A company we deal with."
    title: name
    key_properties: [name]
    properties:
      name: { type: string, meaning: "Its name." }
      risk: { type: integer, meaning: "How risky it is, from 0 to 9." }
    links:
      parent:
        to: Company
        cardinality: one
        inverse: subsidiaries
        meaning: "The company that owns it."
    functions:
      risky:
        returns: boolean
        expression: "risk > 6"
        meaning: "It's risky."
      unpaid:
        returns: integer
        expression: "count(contracts.invoices.filter(i, i.paid == false))"
        meaning: "How many of its invoices aren't paid."
    rules:
      many_unpaid:
        kind: flag
        when: "unpaid > 1"
        severity: high
        meaning: "Two or more of its invoices aren't paid."
      under_a_risky_one:
        kind: flag
        when: "parent.risky == true || parent.parent.risky == true"
        severity: medium
        meaning: "A company above it is risky."
      no_risk_given:
        kind: flag
        when: "risk == null"
        severity: low
        meaning: "Nobody said how risky it is."
    security:
      read: { level: internal }
      raise:
        - when: "risk > 7"
          to: restricted
  Contract:
    meaning: "A contract with a company."
    title: label
    key_properties: [label]
    properties:
      label: { type: string, meaning: "Which contract." }
      ends: { type: date, meaning: "When it ends." }
    links:
      company:
        to: Company
        cardinality: one
        inverse: contracts
        meaning: "Who it's with."
    rules:
      ended:
        kind: flag
        when: "ends < today()"
        severity: low
        meaning: "It has ended."
      risky_company:
        kind: flag
        when: "company.risky == true"
        severity: medium
        meaning: "It's with a risky company."
    security:
      read: { level: public }
      raise:
        - from: company
  Invoice:
    meaning: "An invoice under a contract."
    title: label
    key_properties: [label]
    properties:
      label: { type: string, meaning: "Which invoice." }
      paid: { type: boolean, meaning: "Whether it's paid." }
    links:
      contract:
        to: Contract
        cardinality: one
        inverse: invoices
        meaning: "The contract it's under."
    rules:
      unpaid_and_risky:
        kind: flag
        when: "paid == false && contract.company.risky == true"
        severity: high
        meaning: "It isn't paid, and the company is risky."
      company_owes_more:
        kind: flag
        when: "contract.company.unpaid > 2"
        severity: medium
        meaning: "The company has three or more unpaid invoices."
      its_contract_is_gone:
        kind: flag
        when: "contract.source_missing == true"
        severity: low
        meaning: "The contract is no longer in its source."
    security:
      read: { level: public }
      raise:
        - from: contract
"#;

const DATA: &str = r#"
INSERT INTO sepia.model_versions (version, language, model) VALUES ('{version}', '0.1', '{}');
INSERT INTO sepia.syncs (version) VALUES ('{version}');
INSERT INTO objects."Company" (_id, _level, _first_sync, _last_change, name, risk) SELECT 'c' || n, 1, 1, 1, 'Company ' || n, n % 9 FROM generate_series(1, 12) n;
INSERT INTO objects."Contract" (_id, _level, _first_sync, _last_change, label, ends) SELECT 'k' || n, 0, 1, 1, 'Contract ' || n, CURRENT_DATE + n - 10 FROM generate_series(1, 20) n;
INSERT INTO objects."Invoice" (_id, _level, _first_sync, _last_change, label, paid) SELECT 'i' || n, 0, 1, 1, 'Invoice ' || n, n % 2 = 0 FROM generate_series(1, 40) n;
INSERT INTO sepia.links (from_type, link, from_id, to_type, to_id) SELECT 'Company', 'parent', 'c' || n, 'Company', 'c' || (n / 2) FROM generate_series(2, 12) n;
INSERT INTO sepia.links (from_type, link, from_id, to_type, to_id) SELECT 'Contract', 'company', 'k' || n, 'Company', 'c' || (1 + n % 12) FROM generate_series(1, 20) n;
INSERT INTO sepia.links (from_type, link, from_id, to_type, to_id) SELECT 'Invoice', 'contract', 'i' || n, 'Contract', 'k' || (1 + n % 20) FROM generate_series(1, 40) n;
"#;

/// Numbers that look random and are the same on every run.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: u64) -> u64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (self.0 >> 33) % sides
    }
}

fn compiled() -> Compiled {
    let inputs = Inputs { ontology: MODEL.to_string(), bindings: None, connectors: Vec::new() };
    compile_full(&inputs).unwrap_or_else(|outcome| panic!("the test model doesn't compile: {:#?}", outcome.errors))
}

fn set(client: &mut Client, ty: &str, id: &str, property: &str, value: Value) {
    let old: Option<Value> = client.query_one(&format!("SELECT to_jsonb({property}) FROM objects.\"{ty}\" WHERE _id = $1"), &[&id]).unwrap().get(0);
    client
        .execute(
            &format!("UPDATE objects.\"{ty}\" SET {property} = (jsonb_populate_record(NULL::objects.\"{ty}\", jsonb_build_object('{property}', $2::jsonb))).{property} WHERE _id = $1"),
            &[&id, &value],
        )
        .unwrap();
    let said = property.strip_prefix('_').unwrap_or(property);
    client.execute("INSERT INTO sepia.history (object_type, object_id, property, old_value, new_value, at) VALUES ($1, $2, $3, $4, $5, now())", &[&ty, &id, &said, &old, &value]).unwrap();
}

fn link(client: &mut Client, ty: &str, id: &str, name: &str, to: &str, far: Option<&str>) {
    let said = format!("link:{name}");
    for row in client.query("DELETE FROM sepia.links WHERE from_type = $1 AND from_id = $2 AND link = $3 RETURNING to_id", &[&ty, &id, &name]).unwrap() {
        client.execute("INSERT INTO sepia.history (object_type, object_id, property, old_value, at) VALUES ($1, $2, $3, to_jsonb($4::text), now())", &[&ty, &id, &said, &row.get::<_, String>(0)]).unwrap();
    }
    if let Some(far) = far {
        client.execute("INSERT INTO sepia.links (from_type, link, from_id, to_type, to_id) VALUES ($1, $2, $3, $4, $5)", &[&ty, &name, &id, &to, &far]).unwrap();
        client.execute("INSERT INTO sepia.history (object_type, object_id, property, new_value, at) VALUES ($1, $2, $3, to_jsonb($4::text), now())", &[&ty, &id, &said, &far]).unwrap();
    }
}

/// One change, picked by the dice, and what it was.
fn change(client: &mut Client, dice: &mut Dice) -> String {
    let (c, k, i) = (format!("c{}", 1 + dice.roll(12)), format!("k{}", 1 + dice.roll(20)), format!("i{}", 1 + dice.roll(40)));
    match dice.roll(8) {
        0 | 1 => {
            let risk = if dice.roll(6) == 0 { Value::Null } else { json!(dice.roll(10)) };
            set(client, "Company", &c, "risk", risk.clone());
            format!("{c} risk {risk}")
        }
        2 => {
            // A parent is always one with a lower number, so companies never go round in a circle.
            let n: u64 = c[1..].parse().unwrap();
            let parent = (n > 1 && dice.roll(4) > 0).then(|| format!("c{}", 1 + dice.roll(n - 1)));
            link(client, "Company", &c, "parent", "Company", parent.as_deref());
            format!("{c} parent {parent:?}")
        }
        3 => {
            let to = (dice.roll(5) > 0).then_some(c.as_str());
            link(client, "Contract", &k, "company", "Company", to);
            format!("{k} company {to:?}")
        }
        4 => {
            let to = (dice.roll(5) > 0).then_some(k.as_str());
            link(client, "Invoice", &i, "contract", "Contract", to);
            format!("{i} contract {to:?}")
        }
        5 => {
            let gone = dice.roll(2) == 0;
            set(client, "Contract", &k, "_source_missing", json!(gone));
            format!("{k} missing {gone}")
        }
        6 => {
            let ends: String = client.query_one("SELECT (CURRENT_DATE + $1::int)::text", &[&(dice.roll(20) as i32 - 10)]).unwrap().get(0);
            set(client, "Contract", &k, "ends", json!(ends));
            format!("{k} ends {ends}")
        }
        _ => {
            let paid = dice.roll(2) == 0;
            set(client, "Invoice", &i, "paid", json!(paid));
            format!("{i} paid {paid}")
        }
    }
}

#[test]
fn working_out_what_follows_from_a_change_leaves_nothing_for_working_out_everything() {
    let compiled = compiled();
    let (name, dsn) = store::seeded("follows", &compiled.ontology, &DATA.replace("{version}", &compiled.version));
    let mut client = Client::connect(&dsn, NoTls).unwrap();
    let checker = Checker::new(&compiled.ontology, None, &compiled.profiles);
    checker.run();
    sepia_schema::apply_levels(&mut client, &compiled.ontology, None).unwrap();
    sepia_search::index::update(&mut client, &compiled).unwrap();
    let first = sepia_actions::flags::refresh(&mut client, &compiled, &checker, None).unwrap();
    assert!(first["opened"].as_i64().unwrap() > 10 && first.get("not_checked").is_none(), "{first}");

    let mut dice = Dice(20);
    let (mut opened, mut closed, mut raised, mut found) = (0, 0, 0, 0);
    for round in 0..40 {
        let mark = Mark::now(&mut client).unwrap();
        let line: i64 = client.query_one("SELECT COALESCE(max(id), 0) FROM sepia.history", &[]).unwrap().get(0);
        let made: Vec<String> = (0..1 + dice.roll(3)).map(|_| change(&mut client, &mut dice)).collect();

        // As an action does its levels, and as a sync does the rest.
        let written = sepia_schema::changed_since(&mut client, &compiled.ontology, line).unwrap();
        raised += sepia_schema::apply_levels_to(&mut client, &compiled.ontology, &written).unwrap();
        let changes = Changes::since(&mut client, &mark).unwrap();
        found += sepia_search::index::update_for(&mut client, &compiled, Some(&changes)).unwrap()["entries_changed"].as_i64().unwrap();
        let signals = sepia_actions::flags::refresh_for(&mut client, &compiled, &checker, Some(&changes)).unwrap();
        opened += signals["opened"].as_i64().unwrap();
        closed += signals["closed"].as_i64().unwrap();

        let left = sepia_schema::apply_levels(&mut client, &compiled.ontology, None).unwrap();
        assert_eq!(left, 0, "round {round}: a level was missed after {made:?}");
        let left = sepia_search::index::update(&mut client, &compiled).unwrap();
        assert_eq!((left["entries_changed"].as_i64(), left["entries_removed"].as_i64()), (Some(0), Some(0)), "round {round}: search missed something after {made:?}");
        let left = sepia_actions::flags::refresh(&mut client, &compiled, &checker, None).unwrap();
        assert_eq!((left["opened"].as_i64(), left["closed"].as_i64()), (Some(0), Some(0)), "round {round}: a signal was missed after {made:?}: {left}");
    }
    assert!(opened > 15 && closed > 15 && raised > 20 && found > 20, "too little happened to say anything: {opened} opened, {closed} closed, {raised} levels, {found} entries");

    // With nothing changed, nothing is written. A record a sync made with nothing in it is still checked.
    let mark = Mark::now(&mut client).unwrap();
    let still = sepia_actions::flags::refresh_since(&mut client, &compiled, &checker, &mark).unwrap();
    assert_eq!((still["opened"].as_i64(), still["closed"].as_i64()), (Some(0), Some(0)), "{still}");
    client.batch_execute(&format!("INSERT INTO sepia.syncs (version) VALUES ('{}')", compiled.version)).unwrap();
    client.batch_execute("INSERT INTO objects.\"Company\" (_id, _level, _first_sync, _last_change) SELECT 'empty', 1, max(id), max(id) FROM sepia.syncs").unwrap();
    let empty = sepia_actions::flags::refresh_since(&mut client, &compiled, &checker, &mark).unwrap();
    assert_eq!(empty["opened"], 1, "nobody said how risky it is: {empty}");
    drop(client);
    store::drop(&name);
}
