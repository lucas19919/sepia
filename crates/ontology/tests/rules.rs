//! One broken ontology per validity rule in spec section 15. Each case changes a valid ontology in
//! one place and names the error it must produce, written by hand from the rule.

use sepia_ontology::{Inputs, Outcome, compile, compile_full, read_dir};
use std::path::Path;

const BASE: &str = r#"
language: "0.1"
levels: [public, internal, confidential, restricted]
compartments: [procurement, finance]
interfaces:
  Named:
    meaning: "Has a name."
    properties:
      label: { type: string, meaning: "The name." }
documents:
  kinds:
    note:
      meaning: "A note."
      read: { level: internal }
object_types:
  Supplier:
    meaning: "A firm we buy from."
    aliases: [vendor]
    title: name
    key_properties: [name]
    identity:
      - [vat]
    implements:
      - { interface: Named, map: { label: name } }
    properties:
      name: { type: string, required: true, meaning: "Its name." }
      vat: { type: string, search: exact, meaning: "Its VAT number." }
      remark: { type: text, meaning: "A free-text remark." }
    security:
      read: { level: internal, compartments: [procurement] }
  Order:
    meaning: "An order."
    title: number
    properties:
      number: { type: string, required: true, meaning: "Its number." }
      total: { type: money, meaning: "Its value." }
      cost: { type: money, meaning: "What it cost us." }
      placed_on: { type: date, meaning: "When we placed it." }
      promised_on: { type: date, meaning: "When it was promised." }
      chased_at: { type: timestamp, meaning: "When we last chased it." }
      status: { type: enum, values: [open, done], meaning: "Where it stands." }
      secret: { type: boolean, meaning: "Whether it's secret." }
    links:
      supplier: { to: Supplier, cardinality: one, inverse: orders, meaning: "Who we ordered from." }
    functions:
      days_late:
        returns: integer
        expression: "max(0, days_between(promised_on, today()))"
        meaning: "Days past the promise."
      is_late:
        returns: boolean
        expression: "days_late > 2"
        meaning: "Whether it's late."
      cost_share:
        returns: money
        expression: "cost * 0.5"
        meaning: "Half the cost."
      total_spend:
        over: set
        returns: money
        expression: "sum(records.map(o, o.total))"
        meaning: "The value of these orders."
        aliases: [spend]
    rules:
      promised_after_placed:
        kind: invariant
        must: "promised_on >= placed_on"
        meaning: "An order can't be promised before it's placed."
      overdue:
        kind: flag
        when: "status == 'open' && is_late"
        severity: high
        suggests: [chase]
        meaning: "It's late."
    actions:
      chase:
        meaning: "Chase the carrier."
        use_when: "It's late."
        context: [days_late, supplier.name]
        params:
          budget: { type: money, meaning: "The most we will pay." }
        allowed_if: "status == 'open' && params.budget <= total * 0.05"
        effects:
          - call: carrier.chase
            with: { number: number, budget: params.budget }
        on_done:
          - set: { chased_at: now() }
        undo: irreversible
      close:
        meaning: "Close it."
        use_when: "It's finished."
        context: [status]
        effects:
          - set: { status: done }
        undo: { action: reopen }
      reopen:
        meaning: "Reopen it."
        use_when: "It was closed by mistake."
        context: [status]
        effects:
          - set: { status: open }
        undo: { action: close }
    security:
      read: { level: internal, compartments: [procurement] }
      properties:
        cost: { level: confidential, compartments: [finance] }
      raise:
        - when: "secret"
          to: restricted
      actions:
        chase:
          run: { level: internal }
          eyes: { internal: 2, confidential: 0 }
        close:
          run: { level: internal }
          eyes: 0
        reopen:
          run: { level: internal }
          eyes: 0
      releases:
        - { to: carrier, fields: [number, params.budget] }
    tests:
      - question: "What's our spend?"
        uses: [total_spend, Supplier.name]
  Line:
    meaning: "One line on an order."
    title: position
    properties:
      position: { type: string, required: true, meaning: "Its position." }
    links:
      order: { to: Order, cardinality: one, required: true, inverse: lines, meaning: "The order." }
    security:
      read: { level: internal, compartments: [procurement] }
      raise:
        - from: order
"#;

const CARRIER: &str = r#"
connector: carrier
type: rest
security: { level: public }
operations:
  chase:
    params:
      number: { type: string }
      budget: { type: money }
    returns:
      new_date: { type: date }
    idempotent: true
"#;

const BINDINGS: &str = r#"
language: "0.1"
sources:
  erp: { connector: postgres }
bindings:
  - object_type: Supplier
    from: erp.dbo.Vendor
    source_key: id
    columns:
      name: Name
      vat: Vat
  - object_type: Order
    from: erp.dbo.Header
    source_key: id
    columns:
      number: { sql: "CAST(id AS VARCHAR)" }
      total: { from: Total, currency: EUR }
      status:
        from: State
        map: { 1: open, 2: done }
    links:
      supplier: { column: vendor_id }
  - object_type: Line
    source: erp
    query: "SELECT * FROM dbo.Detail"
    source_key: [header_id, position]
    columns:
      position: position
    links:
      order: { column: header_id }
"#;

fn inputs(ontology: &str) -> Inputs {
    Inputs { ontology: ontology.to_string(), bindings: None, connectors: vec![("carrier".into(), CARRIER.into())] }
}

fn codes(outcome: &Outcome) -> Vec<String> {
    outcome.errors.iter().map(|d| d.code.clone()).collect()
}

fn changed(from: &str, to: &str) -> String {
    assert!(BASE.contains(from), "the base ontology doesn't contain: {from}");
    BASE.replacen(from, to, 1)
}

/// Changes the base ontology and requires exactly this error, with a fix and a path.
#[track_caller]
fn fails(from: &str, to: &str, code: &str) {
    let outcome = compile(&inputs(&changed(from, to)));
    assert!(codes(&outcome).contains(&code.to_string()), "expected `{code}`, got {:?}", codes(&outcome));
    for d in &outcome.errors {
        assert!(!d.fix.is_empty(), "{} has no fix", d.code);
        assert!(!d.path.is_empty() || d.code == "unknown_key", "{} has no path", d.code);
    }
    assert!(!outcome.ok);
    assert!(outcome.model.is_none());
}

#[track_caller]
fn warns(from: &str, to: &str, code: &str) {
    let outcome = compile(&inputs(&changed(from, to)));
    assert!(outcome.ok, "should still compile, got {:?}", codes(&outcome));
    assert!(outcome.warnings.iter().any(|d| d.code == code), "expected warning `{code}`, got {:?}", outcome.warnings);
}

#[test]
fn the_base_compiles_clean() {
    let outcome = compile(&inputs(BASE));
    assert!(outcome.ok, "{:#?}", outcome.errors);
    assert!(outcome.warnings.is_empty(), "{:#?}", outcome.warnings);
}

#[test]
fn a_table_can_be_read_incrementally_but_a_query_cant() {
    let with = |bindings: String| compile(&Inputs { bindings: Some(bindings), ..inputs(BASE) });
    let incremental = BINDINGS.replacen("    from: erp.dbo.Header\n    source_key: id\n", "    from: erp.dbo.Header\n    source_key: id\n    incremental: { column: changed_at, full_every: 12 }\n", 1);
    let compiled = compile_full(&Inputs { bindings: Some(incremental), ..inputs(BASE) }).unwrap_or_else(|o| panic!("{:#?}", o.errors));
    let order = compiled.bindings.as_ref().unwrap().bindings.iter().find(|b| b.object_type == "Order").unwrap();
    let read = order.incremental.as_ref().expect("it's incremental");
    assert_eq!((read.column.as_str(), read.full_every), ("changed_at", 12));
    let on_query = BINDINGS.replacen("    query: \"SELECT * FROM dbo.Detail\"\n", "    query: \"SELECT * FROM dbo.Detail\"\n    incremental: { column: changed_at }\n", 1);
    assert!(codes(&with(on_query)).contains(&"incremental_with_query".to_string()));
    let never_full = BINDINGS.replacen("    from: erp.dbo.Header\n    source_key: id\n", "    from: erp.dbo.Header\n    source_key: id\n    incremental: { column: changed_at, full_every: 0 }\n", 1);
    assert!(codes(&with(never_full)).contains(&"bad_value".to_string()));
}

#[test]
fn the_base_with_bindings_compiles_clean() {
    let with_bindings = Inputs { bindings: Some(BINDINGS.into()), ..inputs(BASE) };
    let outcome = compile(&with_bindings);
    assert!(outcome.ok, "{:#?}", outcome.errors);
}

// Shape

#[test]
fn an_unknown_key_is_an_error_and_suggests_the_right_one() {
    let outcome = compile(&inputs(&changed("title: number", "title: number\n    titel: number")));
    let d = outcome.errors.iter().find(|d| d.code == "unknown_key").expect("unknown_key");
    assert_eq!(d.path, "object_types.Order.titel");
    assert!(d.fix.contains("`title`"), "{}", d.fix);
}

#[test]
fn broken_yaml_is_an_error_not_a_crash() {
    let outcome = compile(&inputs("language: \"0.1\"\n  levels: [oops"));
    assert_eq!(codes(&outcome), ["yaml"]);
}

#[test]
fn every_problem_is_reported_at_once() {
    let broken = changed("title: number", "title: nope").replace("eyes: 0", "eyes: 3");
    let found = codes(&compile(&inputs(&broken)));
    assert!(found.contains(&"unknown_member".to_string()) && found.contains(&"bad_eyes".to_string()), "{found:?}");
}

// Rule 1: names

#[test]
fn rule_1_type_names() {
    fails("  Line:\n", "  line_item:\n", "bad_name");
}

#[test]
fn rule_1_member_names_share_one_set() {
    fails("      is_late:\n        returns", "      cost:\n        returns", "name_clash");
}

#[test]
fn rule_1_member_names_are_snake_case() {
    fails("      is_late:\n        returns", "      isLate:\n        returns", "bad_name");
}

#[test]
fn rule_1_reserved_names() {
    fails("      is_late:\n        returns", "      records:\n        returns", "reserved_name");
    fails("  Line:\n", "  Document:\n", "reserved_name");
}

// Rule 2: header references

#[test]
fn rule_2_title() {
    fails("title: number", "title: nope", "unknown_member");
}

#[test]
fn rule_2_key_properties() {
    fails("key_properties: [name]", "key_properties: [nope]", "unknown_member");
    fails("key_properties: [name]", "key_properties: [name, vat, remark, name, vat, remark]", "too_many_key_properties");
}

#[test]
fn rule_2_shows_first() {
    // Parts of a record, other than identity, and record functions, each once.
    let shown = "title: number
    shows_first: { parts: [measures, history], measures: [days_late, is_late] }";
    let outcome = compile(&inputs(&changed("title: number", shown)));
    assert!(outcome.ok, "{:?}", codes(&outcome));
    let model = outcome.model.unwrap();
    assert_eq!(model["object_types"]["Order"]["shows_first"], serde_json::json!({ "parts": ["measures", "history"], "measures": ["days_late", "is_late"] }));
    // A type that says nothing has nothing first, and every page shows it the default way.
    assert_eq!(model["object_types"]["Supplier"]["shows_first"], serde_json::json!({ "parts": [], "measures": [] }));
    fails("title: number", "title: number
    shows_first: { parts: [layout] }", "unknown_part");
    fails("title: number", "title: number
    shows_first: { parts: [identity] }", "unknown_part");
    fails("title: number", "title: number
    shows_first: { parts: [links, links] }", "repeated");
    fails("title: number", "title: number
    shows_first: { measures: [nope] }", "unknown_member");
    fails("title: number", "title: number
    shows_first: { measures: [total_spend] }", "unknown_member");
    fails("title: number", "title: number
    shows_first: { measures: [total] }", "unknown_member");
    fails("title: number", "title: number
    shows_first: { measures: [days_late, days_late] }", "repeated");
    fails("title: number", "title: number
    shows_first: { measures: [days_late, is_late, cost_share, days_late, is_late, cost_share] }", "too_many_measures");
    fails("title: number", "title: number
    shows_first: { sections: [links] }", "unknown_key");
    fails("title: number", "title: number
    shows_first: [links]", "wrong_shape");
}

#[test]
fn rule_2_when() {
    // A moment is one date or timestamp, a span two, and record functions that return one count too.
    let outcome = compile(&inputs(&changed("title: number", "title: number
    when: chased_at")));
    assert!(outcome.ok, "{:?}", codes(&outcome));
    let model = outcome.model.unwrap();
    assert_eq!(model["object_types"]["Order"]["when"], serde_json::json!({ "at": "chased_at" }));
    assert_eq!(model["object_types"]["Supplier"]["when"], serde_json::Value::Null);
    let outcome = compile(&inputs(&changed("title: number", "title: number
    when: { from: placed_on, to: promised_on }")));
    assert!(outcome.ok, "{:?}", codes(&outcome));
    assert_eq!(outcome.model.unwrap()["object_types"]["Order"]["when"], serde_json::json!({ "from": "placed_on", "to": "promised_on" }));
    fails("title: number", "title: number
    when: nope", "unknown_member");
    fails("title: number", "title: number
    when: number", "type_error");
    fails("title: number", "title: number
    when: total_spend", "unknown_member");
    fails("title: number", "title: number
    when: { from: placed_on }", "missing_key");
    fails("title: number", "title: number
    when: { from: placed_on, to: placed_on }", "repeated");
    fails("title: number", "title: number
    when: { from: placed_on, to: promised_on, by: chased_at }", "unknown_key");
    fails("title: number", "title: number
    when: [placed_on, promised_on]", "wrong_shape");
}

#[test]
fn a_place_says_where_something_is_and_is_only_compared_with_null() {
    let at = "placed_on: { type: date, meaning: \"When we placed it.\" }";
    let with_place = format!("{at}
      shipped_from: {{ type: place, meaning: \"Where it left from.\" }}
      shipped_to: {{ type: place, meaning: \"Where it went.\" }}");
    let base = BASE.replacen(at, &with_place, 1);
    let outcome = compile(&inputs(&base));
    assert!(outcome.ok, "{:?}", codes(&outcome));
    assert_eq!(outcome.model.unwrap()["object_types"]["Order"]["properties"]["shipped_from"]["type"], "place");
    let with = |expression: &str| base.replacen("expression: \"days_late > 2\"", &format!("expression: \"{expression}\""), 1);
    assert!(compile(&inputs(&with("shipped_from != null && days_late > 2"))).ok);
    for broken in ["shipped_from == shipped_to", "shipped_from > shipped_to", "shipped_from == 'x'"] {
        let outcome = compile(&inputs(&with(broken)));
        assert!(codes(&outcome).contains(&"type_error".to_string()), "{broken}: {:?}", codes(&outcome));
    }
    // A misspelt type is still caught, and suggests the right one.
    let outcome = compile(&inputs(&base.replacen("type: place", "type: plaec", 1)));
    assert!(outcome.errors.iter().any(|d| d.code == "unknown_type" && d.fix.contains("place")), "{:?}", outcome.errors);
}

#[test]
fn rule_2_identity() {
    fails("- [vat]", "- [nope]", "unknown_member");
    fails("- [vat]", "- vat", "wrong_shape");
}

// Rule 3: references to things that exist

#[test]
fn rule_3_link_target() {
    fails("to: Supplier", "to: Vendor", "unknown_target");
}

#[test]
fn rule_3_test_uses() {
    fails("uses: [total_spend, Supplier.name]", "uses: [total_spend, Supplier.nope]", "unknown_member");
}

// Rule 4: inverses

#[test]
fn rule_4_inverse_clashes_with_a_member() {
    fails("inverse: orders", "inverse: name", "inverse_clash");
}

// Rule 5: suggests and undo

#[test]
fn rule_5_suggests() {
    fails("suggests: [chase]", "suggests: [nope]", "unknown_action");
}

#[test]
fn rule_5_undo() {
    fails("undo: { action: reopen }", "undo: { action: nope }", "unknown_action");
}

// Rule 6: levels and compartments

#[test]
fn rule_6_level() {
    fails("cost: { level: confidential, compartments: [finance] }", "cost: { level: secret, compartments: [finance] }", "unknown_level");
}

#[test]
fn rule_6_compartment() {
    fails("cost: { level: confidential, compartments: [finance] }", "cost: { level: confidential, compartments: [hr] }", "unknown_compartment");
}

// Rule 7: interfaces

#[test]
fn rule_7_missing_member() {
    fails("{ interface: Named, map: { label: name } }", "{ interface: Named }", "interface_member_missing");
}

#[test]
fn rule_7_unknown_interface() {
    fails("{ interface: Named, map: { label: name } }", "{ interface: Nope }", "unknown_interface");
}

#[test]
fn rule_7_type_mismatch() {
    fails("{ interface: Named, map: { label: name } }", "{ interface: Named, map: { label: on_file } }", "interface_member_missing");
    let broken = BASE.replace("label: { type: string, meaning: \"The name.\" }", "label: { type: date, meaning: \"The name.\" }");
    assert!(codes(&compile(&inputs(&broken))).contains(&"interface_type_mismatch".to_string()));
}

// Rule 8: meaning

#[test]
fn rule_8_property_meaning() {
    fails("number: { type: string, required: true, meaning: \"Its number.\" }", "number: { type: string, required: true }", "missing_meaning");
}

#[test]
fn rule_8_type_meaning() {
    fails("    meaning: \"An order.\"\n", "", "missing_meaning");
}

#[test]
fn rule_8_action_use_when() {
    fails("        use_when: \"It's finished.\"\n", "", "missing_use_when");
}

#[test]
fn rule_8_parameter_meaning() {
    fails("budget: { type: money, meaning: \"The most we will pay.\" }", "budget: { type: money }", "missing_meaning");
}

// Rule 9: aliases

#[test]
fn rule_9_alias_on_two_object_types() {
    fails("meaning: \"An order.\"\n", "meaning: \"An order.\"\n    aliases: [vendor]\n", "alias_clash");
}

#[test]
fn rule_9_alias_on_two_metrics() {
    let broken = changed(
        "      is_late:\n        returns",
        "      other_spend:\n        over: set\n        returns: money\n        expression: \"sum(records.map(o, o.cost))\"\n        meaning: \"Other.\"\n        aliases: [spend]\n      is_late:\n        returns",
    );
    assert!(codes(&compile(&inputs(&broken))).contains(&"alias_clash".to_string()));
}

// Rule 10: expressions parse and type-check

#[test]
fn rule_10_parse_error() {
    fails("expression: \"days_late > 2\"", "expression: \"days_late >\"", "cel_parse");
}

#[test]
fn rule_10_unknown_member_suggests_the_right_one() {
    let outcome = compile(&inputs(&changed("expression: \"days_late > 2\"", "expression: \"days_lat > 2\"")));
    let d = outcome.errors.iter().find(|d| d.code == "unknown_member").expect("unknown_member");
    assert_eq!(d.path, "object_types.Order.functions.is_late.expression");
    assert!(d.fix.contains("`days_late`"), "{}", d.fix);
}

#[test]
fn rule_10_wrong_types() {
    fails("expression: \"days_late > 2\"", "expression: \"status > 2\"", "type_error");
    fails("expression: \"days_late > 2\"", "expression: \"number > 2\"", "type_error");
    fails("expression: \"days_late > 2\"", "expression: \"promised_on - placed_on > 2\"", "type_error");
}

#[test]
fn months_years_and_the_day_of_a_timestamp() {
    let outcome = compile(&inputs(&changed(
        "expression: \"days_late > 2\"",
        "expression: \"month(chased_at) == month(placed_on) && year(placed_on) == date(chased_at)\"",
    )));
    assert!(outcome.ok, "{:#?}", outcome.errors);
    fails("expression: \"days_late > 2\"", "expression: \"month(number) == today()\"", "wrong_arguments");
    fails("expression: \"days_late > 2\"", "expression: \"date(days_late) == today()\"", "wrong_arguments");
}

#[test]
fn rule_10_unknown_enum_value() {
    fails("when: \"status == 'open' && is_late\"", "when: \"status == 'opened' && is_late\"", "unknown_enum_value");
}

#[test]
fn rule_10_rules_cant_be_named() {
    fails("expression: \"days_late > 2\"", "expression: \"overdue\"", "rule_in_expression");
}

#[test]
fn a_member_written_with_brackets_says_to_leave_them_off() {
    let (message, fix) = message_of("expression: \"days_late > 2\"", "expression: \"days_late() > 2\"", "unknown_function");
    assert!(message.contains("member of this record"), "{message}");
    assert!(fix.contains("no brackets"), "{fix}");
}

#[test]
fn rule_10_unknown_function_and_method() {
    fails("expression: \"days_late > 2\"", "expression: \"floor(days_late) > 2\"", "unknown_function");
    fails("expression: \"sum(records.map(o, o.total))\"", "expression: \"sum(records.reduce(o, o.total))\"", "unknown_method");
}

#[test]
fn rule_10_a_path_needs_a_record() {
    fails("expression: \"days_late > 2\"", "expression: \"number.foo > 2\"", "not_a_record");
}

#[test]
fn rule_10_a_metric_cant_be_used_in_an_expression() {
    fails("expression: \"days_late > 2\"", "expression: \"total_spend > total\"", "metric_in_expression");
}

// Rule 11: functions

#[test]
fn rule_11_return_type() {
    fails("returns: boolean", "returns: date", "wrong_return");
}

#[test]
fn rule_11_set_function_uses_records() {
    fails("expression: \"sum(records.map(o, o.total))\"", "expression: \"total\"", "set_without_records");
}

#[test]
fn rule_11_records_only_in_a_set_function() {
    fails("expression: \"days_late > 2\"", "expression: \"count(records) > 2\"", "records_outside_set");
}

// Rule 12: conditions are boolean

#[test]
fn rule_12_must() {
    fails("must: \"promised_on >= placed_on\"", "must: \"promised_on\"", "not_boolean");
}

#[test]
fn rule_12_when() {
    fails("when: \"status == 'open' && is_late\"", "when: \"days_late\"", "not_boolean");
}

#[test]
fn rule_12_allowed_if() {
    fails("allowed_if: \"status == 'open' && params.budget <= total * 0.05\"", "allowed_if: \"params.budget\"", "not_boolean");
}

#[test]
fn rule_12_raise() {
    fails("- when: \"secret\"", "- when: \"number\"", "not_boolean");
}

#[test]
fn rules_use_the_right_key() {
    fails("must: \"promised_on >= placed_on\"", "when: \"promised_on >= placed_on\"", "wrong_rule_key");
}

// Rule 13: no function cycles

#[test]
fn rule_13_cycle() {
    fails("expression: \"max(0, days_between(promised_on, today()))\"", "expression: \"is_late ? 1 : 0\"", "function_cycle");
}

// Rule 14: params and previous

#[test]
fn rule_14_params_outside_an_action() {
    fails("expression: \"days_late > 2\"", "expression: \"params.budget > total\"", "params_outside_action");
}

#[test]
fn rule_14_unknown_param() {
    fails("params.budget <= total * 0.05", "params.limit <= total * 0.05", "unknown_param");
}

#[test]
fn rule_14_previous_outside_undo() {
    fails("expression: \"days_late > 2\"", "expression: \"previous(days_late) > 2\"", "previous_outside_undo");
}

// Rule 15: effects

#[test]
fn rule_15_target_exists() {
    fails("- set: { status: done }", "- set: { state: done }", "unknown_target");
}

#[test]
fn rule_15_value_fits() {
    fails("- set: { chased_at: now() }", "- set: { chased_at: total }", "wrong_value_type");
}

#[test]
fn rule_15_enum_value() {
    fails("- set: { status: done }", "- set: { status: finished }", "unknown_enum_value");
}

#[test]
fn rule_15_null_only_clears_optional() {
    fails("- set: { status: done }", "- set: { number: null }", "clear_required");
}

#[test]
fn rule_15_for_each_needs_records() {
    fails("- set: { status: done }", "- for_each: number\n            set: { position: \"'1'\" }", "for_each_not_records");
}

#[test]
fn an_unknown_effect_is_an_error() {
    fails("- set: { status: done }", "- archive: this", "unknown_effect");
    // `delete` is an effect from language 0.2 on, so a 0.1 file is told to say 0.2.
    fails("- set: { status: done }", "- delete: this", "needs_0_2");
}

// Rule 16: one call, alone

#[test]
fn rule_16_call_with_effects() {
    fails(
        "- call: carrier.chase\n            with: { number: number, budget: params.budget }",
        "- set: { status: done }\n          - call: carrier.chase\n            with: { number: number, budget: params.budget }",
        "call_with_effects",
    );
}

#[test]
fn rule_16_two_calls() {
    fails(
        "- call: carrier.chase\n            with: { number: number, budget: params.budget }",
        "- call: carrier.chase\n            with: { number: number, budget: params.budget }\n          - call: carrier.chase\n            with: { number: number, budget: params.budget }",
        "too_many_calls",
    );
}

// Rule 17: on_done

#[test]
fn rule_17_on_done_needs_a_call() {
    fails("- set: { status: done }", "- set: { status: done }\n        on_done:\n          - set: { chased_at: now() }", "on_done_without_call");
}

#[test]
fn rule_17_no_call_in_on_done() {
    fails("- set: { chased_at: now() }", "- call: carrier.chase\n            with: { number: number, budget: params.budget }", "call_in_on_done");
}

// Rule 18: calls match the profile

#[test]
fn rule_18_unknown_system() {
    fails("- call: carrier.chase", "- call: courier.chase", "unknown_system");
}

#[test]
fn rule_18_unknown_operation() {
    fails("- call: carrier.chase", "- call: carrier.hurry", "unknown_operation");
}

#[test]
fn rule_18_missing_parameter() {
    fails("with: { number: number, budget: params.budget }", "with: { number: number }", "missing_parameter");
}

#[test]
fn rule_18_extra_parameter() {
    fails("with: { number: number, budget: params.budget }", "with: { number: number, budget: params.budget, rush: true }", "unknown_parameter");
}

#[test]
fn rule_18_parameter_type() {
    fails("with: { number: number, budget: params.budget }", "with: { number: number, budget: number }", "wrong_value_type");
}

#[test]
fn result_is_readable_in_on_done_only() {
    let good = changed("- set: { chased_at: now() }", "- set: { promised_on: result.new_date }");
    assert!(compile(&inputs(&good)).ok);
    fails("- set: { chased_at: now() }", "- set: { promised_on: result.other }", "unknown_result");
    fails("expression: \"days_late > 2\"", "expression: \"result.new_date > today()\"", "result_outside_on_done");
}

// Rule 19: creating

#[test]
fn rule_19_target_none_must_create() {
    fails("meaning: \"Close it.\"\n", "meaning: \"Close it.\"\n        target: none\n", "target_none_without_create");
}

#[test]
fn rule_19_create_sets_required_properties() {
    fails("- set: { status: done }", "- create: Line\n            link: { order: this }", "create_missing_required");
}

#[test]
fn rule_19_create_sets_required_links() {
    fails("- set: { status: done }", "- create: Line\n            set: { position: \"'1'\" }", "create_missing_required");
}

#[test]
fn creating_with_everything_set_is_valid() {
    let good = changed("- set: { status: done }", "- create: Line\n            set: { position: \"'1'\" }\n            link: { order: this }");
    let outcome = compile(&inputs(&good));
    assert!(outcome.ok, "{:#?}", outcome.errors);
}

// Rule 20: context

#[test]
fn rule_20_context_path() {
    fails("context: [days_late, supplier.name]", "context: [days_late, supplier.nope]", "unknown_member");
}

// Rule 21: every action has security

#[test]
fn rule_21_missing_entry() {
    fails("        close:\n          run: { level: internal }\n          eyes: 0\n", "", "missing_action_security");
}

#[test]
fn rule_21_entry_for_an_unknown_action() {
    fails("        close:\n          run: { level: internal }", "        shut:\n          run: { level: internal }", "unknown_action");
}

#[test]
fn rule_21_needs_run_and_eyes() {
    fails("        close:\n          run: { level: internal }\n          eyes: 0\n", "        close:\n          run: { level: internal }\n", "missing_key");
}

// Rule 22: run and eyes

#[test]
fn rule_22_run_below_read() {
    fails("        close:\n          run: { level: internal }", "        close:\n          run: { level: public }", "run_below_read");
}

#[test]
fn rule_22_bad_eyes() {
    fails("        close:\n          run: { level: internal }\n          eyes: 0", "        close:\n          run: { level: internal }\n          eyes: 1", "bad_eyes");
}

#[test]
fn rule_22_map_needs_the_run_level() {
    fails("eyes: { internal: 2, confidential: 0 }", "eyes: { confidential: 0 }", "eyes_missing_run_level");
}

const CASES: &str = "eyes:
            - when: \"params.budget <= money(200, 'EUR')\"
              eyes: 0
            - eyes: 2";

#[test]
fn rule_22_eyes_can_depend_on_the_values() {
    let model = changed("eyes: { internal: 2, confidential: 0 }", CASES);
    let outcome = compile(&inputs(&model));
    assert!(outcome.ok, "{:#?}", outcome.errors);
    assert!(outcome.warnings.is_empty(), "{:#?}", outcome.warnings);
    let compiled = outcome.model.unwrap();
    let eyes = &compiled["object_types"]["Order"]["actions"]["chase"]["eyes"];
    assert_eq!(eyes[0]["when"], "params.budget <= money(200, 'EUR')", "{eyes}");
    assert_eq!(eyes[0]["eyes"], 0);
    assert_eq!(eyes[1]["eyes"], 2);
    assert!(eyes[1].get("when").is_none());
    // A case can still go by level.
    let by_level = CASES.replace("eyes: 2", "eyes: { internal: 2, confidential: 0 }");
    assert!(compile(&inputs(&changed("eyes: { internal: 2, confidential: 0 }", &by_level))).ok);
}

#[test]
fn rule_22_the_last_case_covers_everything_else() {
    fails("eyes: { internal: 2, confidential: 0 }", &CASES.replace("- eyes: 2", "- when: \"status == 'open'\"
              eyes: 2"), "eyes_last_has_when");
    let early = "eyes:
            - eyes: 0
            - when: \"status == 'open'\"
              eyes: 2";
    fails("eyes: { internal: 2, confidential: 0 }", early, "eyes_case_without_when");
    fails("eyes: { internal: 2, confidential: 0 }", "eyes: []", "empty_eyes");
}

#[test]
fn rule_22_each_case_is_checked() {
    fails("eyes: { internal: 2, confidential: 0 }", &CASES.replace("eyes: 0", "eyes: 1"), "bad_eyes");
    fails("eyes: { internal: 2, confidential: 0 }", &CASES.replace("eyes: 2", "eyes: { confidential: 0 }"), "eyes_missing_run_level");
    fails("eyes: { internal: 2, confidential: 0 }", &CASES.replace("params.budget <= money(200, 'EUR')", "params.budget"), "not_boolean");
    fails("eyes: { internal: 2, confidential: 0 }", &CASES.replace("params.budget", "params.nope"), "unknown_param");
    fails("eyes: { internal: 2, confidential: 0 }", &CASES.replace("eyes: 2", "eyes: [{ eyes: 2 }]"), "nested_eyes");
}

#[test]
fn rule_22_a_case_that_reads_more_than_run_can_be_probed() {
    warns("eyes: { internal: 2, confidential: 0 }", &CASES.replace("params.budget <= money(200, 'EUR')", "cost <= money(200, 'EUR')"), "eyes_probe");
}

#[test]
fn a_profile_can_hold_the_connectors_own_details() {
    let profile = CARRIER.replace("operations:", "rest:
  base_path: /api
operations:").replace("    idempotent: true", "    idempotent: true
    rest: { method: POST, path: /chase }");
    let outcome = compile(&Inputs { ontology: BASE.to_string(), bindings: None, connectors: vec![("carrier".into(), profile)] });
    assert!(outcome.ok, "{:#?}", outcome.errors);
}

#[test]
fn a_profile_can_hold_its_connectors_own_section_named_after_its_type() {
    let profile = CARRIER.replace("type: rest", "type: mail").replace("operations:", "mail:
  from_name: Accounts
operations:").replace("    idempotent: true", "    idempotent: true
    mail: { subject: \"About {number}\", text: \"We'll pay up to {budget}.\" }");
    let outcome = compile(&Inputs { ontology: BASE.to_string(), bindings: None, connectors: vec![("carrier".into(), profile.clone())] });
    assert!(outcome.ok, "{:#?}", outcome.errors);
    // Only the section its own type names: another connector's is still a mistake.
    let other = profile.replace("type: mail", "type: files");
    let outcome = compile(&Inputs { ontology: BASE.to_string(), bindings: None, connectors: vec![("carrier".into(), other)] });
    assert!(outcome.errors.iter().any(|e| e.code == "unknown_key" && e.path.ends_with(".mail")), "{:#?}", outcome.errors);
}

// Rule 23: parts only add

#[test]
fn rule_23_part_below_read() {
    fails("cost: { level: confidential, compartments: [finance] }", "cost: { level: public }", "part_below_read");
}

// Rule 24: raise

#[test]
fn rule_24_raise_cant_follow_a_link() {
    fails("- when: \"secret\"", "- when: \"supplier.name == 'x'\"", "raise_follows_link");
}

#[test]
fn rule_24_raise_goes_above_read() {
    fails("to: restricted", "to: internal", "raise_not_above_read");
}

#[test]
fn rule_24_from_needs_a_one_link() {
    fails("- from: order", "- from: position", "raise_from_not_one");
}

#[test]
fn rule_24_from_cant_loop() {
    let broken = changed("      raise:\n        - when: \"secret\"\n          to: restricted", "      raise:\n        - from: lines_first");
    let broken = broken.replace(
        "    links:\n      supplier: { to: Supplier, cardinality: one, inverse: orders, meaning: \"Who we ordered from.\" }",
        "    links:\n      supplier: { to: Supplier, cardinality: one, inverse: orders, meaning: \"Who we ordered from.\" }\n      lines_first: { to: Line, cardinality: one, inverse: first_of, meaning: \"The first line.\" }",
    );
    let found = codes(&compile(&inputs(&broken)));
    assert!(found.contains(&"raise_from_cycle".to_string()), "{found:?}");
}

// Rule 25: writing down

#[test]
fn rule_25_sending_data_to_a_lower_level() {
    fails("- { to: carrier, fields: [number, params.budget] }", "- { to: carrier, fields: [number] }", "write_down");
}

#[test]
fn rule_25_setting_a_less_protected_property() {
    fails("- set: { status: done }", "- set: { total: cost }", "write_down");
}

#[test]
fn rule_25_a_function_carries_what_it_reads() {
    fails("- set: { status: done }", "- set: { total: cost_share }", "write_down");
}

#[test]
fn rule_25_filling_an_undos_parameter_from_something_more_protected() {
    fails("        undo: irreversible", "        undo: { action: chase, with: { budget: previous(cost) } }", "write_down");
}

#[test]
fn rule_25_an_undos_parameter_can_be_released_or_protected() {
    let broken = changed("        undo: irreversible", "        undo: { action: chase, with: { budget: previous(cost) } }");
    let released = broken.replace(
        "- { to: carrier, fields: [number, params.budget] }",
        "- { to: carrier, fields: [number, params.budget] }\n        - { to: chase.budget, fields: [\"previous(cost)\"] }",
    );
    let outcome = compile(&inputs(&released));
    assert!(outcome.ok, "{:#?}", outcome.errors);
    let protected = broken.replace(
        "budget: { type: money, meaning: \"The most we will pay.\" }",
        "budget: { type: money, meaning: \"The most we will pay.\", security: { level: confidential, compartments: [finance] } }",
    ).replace(
        "- { to: carrier, fields: [number, params.budget] }",
        "- { to: carrier, fields: [number, params.budget] }",
    );
    let outcome = compile(&inputs(&protected));
    assert!(outcome.ok, "{:#?}", outcome.errors);
}

#[test]
fn rule_25_a_release_allows_it() {
    let good = changed("- set: { status: done }", "- set: { total: cost }").replace(
        "- { to: carrier, fields: [number, params.budget] }",
        "- { to: carrier, fields: [number, params.budget] }\n        - { to: total, fields: [cost] }",
    );
    let outcome = compile(&inputs(&good));
    assert!(outcome.ok, "{:#?}", outcome.errors);
}

// Messages an AI fixes from. A fresh agent fixed a broken file from these alone, and the ones below
// are what it found unclear. Security decisions must go to a person, not be made to clear an error.

fn message_of(from: &str, to: &str, code: &str) -> (String, String) {
    let outcome = compile(&inputs(&changed(from, to)));
    let d = outcome.errors.iter().find(|d| d.code == code).unwrap_or_else(|| panic!("no {code}: {:?}", codes(&outcome)));
    (d.message.clone(), d.fix.clone())
}

#[test]
fn a_release_can_name_a_property_of_a_record_an_action_creates() {
    let model = changed("- set: { status: done }", "- create: Line\n            set: { position: code }\n            link: { order: this }")
        .replace("      secret: { type: boolean, meaning: \"Whether it's secret.\" }", "      secret: { type: boolean, meaning: \"Whether it's secret.\" }\n      code: { type: string, meaning: \"A code we keep to ourselves.\" }")
        .replace("        cost: { level: confidential, compartments: [finance] }", "        cost: { level: confidential, compartments: [finance] }\n        code: { level: confidential, compartments: [finance] }");
    let outcome = compile(&inputs(&model));
    let d = outcome.errors.iter().find(|d| d.code == "write_down").unwrap_or_else(|| panic!("{:?}", codes(&outcome)));
    assert!(d.fix.contains("- { to: Line.position, fields: [code] }"), "{}", d.fix);
    let release = "        - { to: carrier, fields: [number, params.budget] }";
    let released = model.replace(release, &format!("{release}\n        - {{ to: Line.position, fields: [code] }}"));
    let outcome = compile(&inputs(&released));
    assert!(outcome.ok, "{:#?}", outcome.errors);
    let nowhere = model.replace(release, &format!("{release}\n        - {{ to: Line.nothing, fields: [code] }}"));
    assert!(codes(&compile(&inputs(&nowhere))).contains(&"unknown_target".to_string()));
}

#[test]
fn write_down_names_both_levels_and_asks_for_a_person() {
    let (message, fix) = message_of("- { to: carrier, fields: [number, params.budget] }", "- { to: carrier, fields: [number] }", "write_down");
    assert!(message.contains("`internal` with procurement") && message.contains("`public`"), "{message}");
    assert!(fix.contains("have a person confirm"), "{fix}");
}

#[test]
fn missing_security_doesnt_suggest_zero_eyes() {
    let (_, fix) = message_of("        close:\n          run: { level: internal }\n          eyes: 0\n", "", "missing_action_security");
    assert!(fix.contains("eyes: ..."), "{fix}");
    assert!(fix.contains("safe to run with no review"), "{fix}");
}

#[test]
fn bad_eyes_says_what_eyes_means() {
    let (_, fix) = message_of("eyes: { internal: 2, confidential: 0 }", "eyes: { internal: 3, confidential: 0 }", "bad_eyes");
    assert!(fix.contains("one person approves") && fix.contains("have a person confirm"), "{fix}");
}

#[test]
fn a_cycle_shows_the_whole_loop_and_each_expression() {
    let (message, fix) = message_of("expression: \"max(0, days_between(promised_on, today()))\"", "expression: \"is_late ? 1 : 0\"", "function_cycle");
    assert!(message.contains("days_late > 2") && message.contains("is_late ? 1 : 0"), "{message}");
    assert!(fix.contains("`meaning`"), "{fix}");
}

#[test]
fn a_missing_parameter_gives_its_type() {
    let (message, _) = message_of("with: { number: number, budget: params.budget }", "with: { number: number }", "missing_parameter");
    assert!(message.contains("of type money"), "{message}");
}

// Warnings

#[test]
fn warning_context_needs_more_than_run() {
    warns("context: [days_late, supplier.name]", "context: [days_late, cost]", "context_needs_more");
}

#[test]
fn warning_allowed_if_can_be_probed() {
    warns("params.budget <= total * 0.05", "params.budget <= cost * 0.05", "allowed_if_probe");
}

#[test]
fn warning_text_in_logic() {
    let with_rule = BASE.replace(
        "    security:\n      read: { level: internal, compartments: [procurement] }\n  Order:",
        "    rules:\n      odd_remark:\n        kind: flag\n        when: \"remark.contains('odd')\"\n        severity: low\n        meaning: \"The remark looks odd.\"\n    security:\n      read: { level: internal, compartments: [procurement] }\n  Order:",
    );
    let outcome = compile(&inputs(&with_rule));
    assert!(outcome.warnings.iter().any(|d| d.code == "text_in_logic"), "{:?}", outcome.warnings);
}

#[test]
fn warning_setting_a_source_owned_property() {
    let with_bindings = Inputs { bindings: Some(BINDINGS.into()), ..inputs(BASE) };
    let outcome = compile(&with_bindings);
    assert!(outcome.warnings.iter().any(|d| d.code == "set_source_owned" && d.path.contains("close")), "{:?}", outcome.warnings);
}

#[test]
fn a_record_an_action_makes_has_no_source_to_overwrite_it() {
    let creating = changed("- set: { status: done }", "- create: Line\n            set: { position: \"'1'\" }\n            link: { order: this }");
    let outcome = compile(&Inputs { bindings: Some(BINDINGS.into()), ..inputs(&creating) });
    assert!(outcome.ok, "{:#?}", outcome.errors);
    assert!(!outcome.warnings.iter().any(|d| d.code == "set_source_owned" && d.path.contains("close")), "{:?}", outcome.warnings);
}

#[test]
fn warning_unbound_type_and_required_property() {
    let without_line = BINDINGS.split("  - object_type: Line").next().unwrap().to_string();
    let outcome = compile(&Inputs { bindings: Some(without_line), ..inputs(BASE) });
    assert!(outcome.warnings.iter().any(|d| d.code == "type_unbound" && d.path.contains("Line")), "{:?}", outcome.warnings);
    assert!(outcome.warnings.iter().any(|d| d.code == "required_unbound" && d.path.contains("position")), "{:?}", outcome.warnings);
}

// Bindings

#[track_caller]
fn binding_fails(from: &str, to: &str, code: &str) {
    assert!(BINDINGS.contains(from), "the bindings don't contain: {from}");
    let outcome = compile(&Inputs { bindings: Some(BINDINGS.replacen(from, to, 1)), ..inputs(BASE) });
    assert!(codes(&outcome).contains(&code.to_string()), "expected `{code}`, got {:?}", codes(&outcome));
}

#[test]
fn bindings_object_type() {
    binding_fails("object_type: Supplier", "object_type: Vendor", "unknown_target");
}

#[test]
fn bindings_hold_one_statement() {
    binding_fails("from: erp.dbo.Vendor", "from: erp.dbo.Vendor\n    where: \"1 = 1; DROP TABLE x\"", "several_statements");
    binding_fails("number: { sql: \"CAST(id AS VARCHAR)\" }", "number: { sql: \"CAST(id AS VARCHAR); SELECT 1\" }", "several_statements");
    let quoted = compile(&Inputs { bindings: Some(BINDINGS.replacen("from: erp.dbo.Vendor", "from: erp.dbo.Vendor\n    where: \"Name <> 'a;b' -- no; really\"", 1)), ..inputs(BASE) });
    assert!(!codes(&quoted).contains(&"several_statements".to_string()), "{:?}", codes(&quoted));
}

#[test]
fn the_spec_comes_with_the_compiler() {
    assert!(sepia_ontology::SPEC.contains("## 13. Bindings"));
}

#[test]
fn bindings_source() {
    binding_fails("from: erp.dbo.Vendor", "from: crm.dbo.Vendor", "unknown_source");
    binding_fails("source: erp", "source: crm", "unknown_source");
}

#[test]
fn bindings_need_one_way_to_read() {
    binding_fails("from: erp.dbo.Vendor", "from: erp.dbo.Vendor\n    query: \"SELECT 1\"", "bad_binding_source");
}

#[test]
fn bindings_column_target() {
    binding_fails("vat: Vat", "tax_id: Vat", "unknown_target");
}

#[test]
fn bindings_enum_map() {
    binding_fails("map: { 1: open, 2: done }", "map: { 1: opened, 2: done }", "unknown_enum_value");
}

#[test]
fn bindings_money_needs_a_currency() {
    binding_fails("total: { from: Total, currency: EUR }", "total: { from: Total }", "missing_currency");
}

#[test]
fn bindings_currency_can_come_from_a_column() {
    let bindings = BINDINGS.replace("total: { from: Total, currency: EUR }", "total: { from: Total, currency_from: Currency }");
    let outcome = compile(&Inputs { bindings: Some(bindings), ..inputs(BASE) });
    assert!(outcome.ok, "{:#?}", outcome.errors);
    binding_fails("total: { from: Total, currency: EUR }", "total: { from: Total, currency: EUR, currency_from: Currency }", "bad_column");
    binding_fails("name: Name", "name: { from: Name, currency: EUR }", "bad_column");
}

/// A second source for Supplier and Order, added to the valid bindings.
fn with_second_source(extra: &str) -> Inputs {
    let bindings = BINDINGS.replace("bindings:\n", &format!("  crm: {{ connector: salesforce }}\nbindings:\n{extra}"));
    Inputs { bindings: Some(bindings), ..inputs(BASE) }
}

#[test]
fn a_link_needs_its_target_bound_from_the_same_source() {
    let extra = "  - object_type: Order\n    from: crm.sobjects.Order\n    source_key: Id\n    columns:\n      number: Number\n    links:\n      supplier: { column: VendorId }\n";
    let outcome = compile(&with_second_source(extra));
    assert!(outcome.errors.iter().any(|d| d.code == "link_other_source"), "{:#?}", outcome.errors);
    assert!(outcome.errors.iter().all(|d| !d.fix.is_empty()));
    // With Supplier bound from there too, the link has somewhere to point.
    let both = format!("  - object_type: Supplier\n    from: crm.sobjects.Account\n    source_key: Id\n    columns:\n      name: Name\n{extra}");
    let outcome = compile(&with_second_source(&both));
    assert!(!outcome.errors.iter().any(|d| d.code == "link_other_source"), "{:#?}", outcome.errors);
}

/// Supplier from a query that joins the ERP and the CRM, with each value's source and each source's row.
const JOINED: &str = "  - object_type: Supplier\n    sources: [erp, crm]\n    query: \"SELECT v.id, a.Id AS account_id, v.Vat, a.Name FROM erp.dbo.Vendor v JOIN crm.sobjects.Account a ON a.Vat = v.Vat\"\n    source_key: Vat\n    row_keys: { erp: id, crm: account_id }\n    columns:\n      name: { from: Name, source: crm }\n      vat: { from: Vat, source: erp }\n      remark: { sql: \"'joined'\" }\n";

#[test]
fn a_binding_can_join_several_sources() {
    let compiled = compile_full(&with_second_source(JOINED)).unwrap_or_else(|o| panic!("{:#?}", o.errors));
    let joined = compiled.bindings.as_ref().unwrap().bindings.iter().find(|b| b.joins_sources()).expect("the joined binding");
    assert_eq!(joined.read_sources(), ["erp", "crm"]);
    assert_eq!(joined.record_source(), "erp+crm");
    assert_eq!(joined.row_keys.get("crm").map(String::as_str), Some("account_id"));
    assert_eq!(joined.columns["name"].source.as_deref(), Some("crm"));
    assert_eq!(joined.columns["remark"].source, None, "a value worked out from both says no one source");
    // A binding over one source reads as it always has.
    let line = compiled.bindings.as_ref().unwrap().bindings.iter().find(|b| b.object_type == "Line").unwrap();
    assert_eq!((line.read_sources(), line.record_source(), line.joins_sources()), (vec!["erp".to_string()], "erp".to_string(), false));
    let vendor = compiled.bindings.as_ref().unwrap().bindings.iter().find(|b| b.from.as_deref() == Some("erp.dbo.Vendor")).unwrap();
    assert_eq!(vendor.read_sources(), ["erp"]);
}

#[test]
fn a_joined_binding_says_its_sources_and_rows() {
    let fails = |from: &str, to: &str, code: &str| {
        assert!(JOINED.contains(from), "the joined binding doesn't contain: {from}");
        let outcome = compile(&with_second_source(&JOINED.replacen(from, to, 1)));
        assert!(codes(&outcome).contains(&code.to_string()), "expected `{code}`, got {:#?}", outcome.errors);
        assert!(outcome.errors.iter().all(|d| !d.fix.is_empty() && !d.path.is_empty()), "{:#?}", outcome.errors);
    };
    fails("sources: [erp, crm]", "sources: [erp]", "one_source_joined");
    fails("sources: [erp, crm]", "sources: [erp, erp]", "bad_value");
    fails("sources: [erp, crm]", "sources: [erp, lists]", "unknown_source");
    fails("sources: [erp, crm]", "sources: [erp, crm]\n    source: erp", "bad_binding_source");
    fails("sources: [erp, crm]", "sources: [erp, crm]\n    from: erp.dbo.Vendor", "bad_binding_source");
    fails("source_key: Vat\n", "source_key: Vat\n    where: \"1 = 1\"\n", "where_with_query");
    fails("source_key: Vat\n", "source_key: Vat\n    incremental: { column: changed_at }\n", "incremental_with_query");
    fails("row_keys: { erp: id, crm: account_id }", "row_keys: { erp: id, cms: account_id }", "unknown_source");
    fails("row_keys: { erp: id, crm: account_id }", "row_keys: { erp: id }", "missing_row_key");
    fails("name: { from: Name, source: crm }", "name: { from: Name, source: lists }", "unknown_source");
    // A link from a joined row has no one source's key to follow, so it's matched on a property.
    fails("remark: { sql: \"'joined'\" }\n", "remark: { sql: \"'joined'\" }\n    links:\n      orders: { column: id }\n", "link_from_joined");
    // `row_keys` and a column's `source` only go with `sources`.
    binding_fails("source_key: [header_id, position]", "source_key: [header_id, position]\n    row_keys: { erp: id }", "row_keys_without_sources");
    binding_fails("position: position", "position: { from: position, source: erp }", "column_source_without_sources");
    // A source whose name holds `+` or `:` can't be joined, because a record's id is made from the names.
    let plus = with_second_source(&JOINED.replace("[erp, crm]", "[erp, \"c+m\"]").replace("crm: account_id", "\"c+m\": account_id").replace("source: crm", "source: \"c+m\""));
    let plus = Inputs { bindings: plus.bindings.map(|b| b.replace("  crm: { connector: salesforce }", "  \"c+m\": { connector: salesforce }")), ..plus };
    assert!(codes(&compile(&plus)).contains(&"bad_value".to_string()), "{:#?}", compile(&plus).errors);
}

#[test]
fn a_link_to_a_joined_type_is_matched_on_a_property() {
    let link = "  - object_type: Order\n    from: crm.sobjects.Order\n    source_key: Id\n    columns:\n      number: Number\n    links:\n      supplier: { column: VendorVat }\n";
    let only_joined = BINDINGS.replace("  - object_type: Supplier\n    from: erp.dbo.Vendor\n    source_key: id\n    columns:\n      name: Name\n      vat: Vat\n", "");
    let bindings = only_joined.replace("bindings:\n", &format!("  crm: {{ connector: salesforce }}\nbindings:\n{JOINED}{link}"));
    let from_crm = |outcome: &Outcome| outcome.errors.iter().any(|d| d.code == "link_other_source" && d.message.contains("`crm`"));
    let outcome = compile(&Inputs { bindings: Some(bindings.clone()), ..inputs(BASE) });
    assert!(from_crm(&outcome), "{:#?}", outcome.errors);
    let on = bindings.replace("supplier: { column: VendorVat }", "supplier: { column: VendorVat, on: vat }");
    let outcome = compile(&Inputs { bindings: Some(on), ..inputs(BASE) });
    assert!(!from_crm(&outcome), "{:#?}", outcome.errors);
}

#[test]
fn a_link_on_a_property_matches_a_target_from_another_source() {
    // An order from the CRM points at the supplier with its VAT number, wherever that supplier came from.
    let extra = "  - object_type: Order\n    from: crm.sobjects.Order\n    source_key: Id\n    columns:\n      number: Number\n    links:\n      supplier: { column: VendorVat, on: vat }\n";
    let outcome = compile(&with_second_source(extra));
    assert!(outcome.ok, "{:#?}", outcome.errors);
    assert!(!outcome.warnings.iter().any(|d| d.code == "link_never_matches"), "{:#?}", outcome.warnings);
    // `sql` works out the value, or a list of values, in place of a column.
    let worked_out = extra.replace("{ column: VendorVat, on: vat }", "{ sql: \"string_split(Vats, ';')\", on: vat }");
    assert!(compile(&with_second_source(&worked_out)).ok);
    let statements = extra.replace("{ column: VendorVat, on: vat }", "{ sql: \"Vat; SELECT 1\", on: vat }");
    assert!(compile(&with_second_source(&statements)).errors.iter().any(|d| d.code == "several_statements"));
    // A property the supplier doesn't have, or money, can't be matched.
    let wrong = extra.replace("on: vat", "on: tax_id");
    let outcome = compile(&with_second_source(&wrong));
    assert!(outcome.errors.iter().any(|d| d.code == "unknown_property" && d.path.ends_with("supplier.on") && d.fix.contains("vat")), "{:#?}", outcome.errors);
    // One that nothing fills is allowed, but it never finds anything.
    let unbound = BINDINGS.replace("      vat: Vat\n", "");
    let outcome = compile(&Inputs { bindings: Some(unbound.replace("bindings:\n", &format!("  crm: {{ connector: salesforce }}\nbindings:\n{extra}"))), ..inputs(BASE) });
    assert!(outcome.warnings.iter().any(|d| d.code == "link_never_matches"), "{:#?}", outcome.warnings);
}

#[test]
fn only_a_one_link_by_its_own_name_is_matched_on_a_property() {
    let money = BINDINGS.replace("supplier: { column: vendor_id }", "supplier: { column: vendor_id }\n  - object_type: Line\n    from: erp.dbo.Other\n    source_key: id\n    columns:\n      position: position\n    links:\n      order: { column: total, on: total }");
    let outcome = compile(&Inputs { bindings: Some(money), ..inputs(BASE) });
    assert!(outcome.errors.iter().any(|d| d.code == "bad_link_binding"), "{:#?}", outcome.errors);
    // Bound by the inverse's name, a supplier would need several orders in one column.
    binding_fails("      vat: Vat\n", "      vat: Vat\n    links:\n      orders: { column: OrderNo, on: number }\n", "link_on_inverse");
    binding_fails("supplier: { column: vendor_id }", "supplier: { columns: [a, b], on: vat }", "bad_link_binding");
    binding_fails("supplier: { column: vendor_id }", "supplier: { column: a, sql: \"b\", on: vat }", "bad_link_binding");
    binding_fails("supplier: { column: vendor_id }", "supplier: { sql: \"vendor_id\" }", "bad_link_binding");
}

#[test]
fn it_warns_when_two_bindings_tie_for_a_property() {
    let extra = "  - object_type: Supplier\n    from: crm.sobjects.Account\n    source_key: Id\n    columns:\n      name: Name\n";
    let outcome = compile(&with_second_source(extra));
    assert!(outcome.ok, "{:#?}", outcome.errors);
    assert!(outcome.warnings.iter().any(|d| d.code == "priority_tie" && d.path.ends_with("name")), "{:#?}", outcome.warnings);
    let ranked = extra.replace("source_key: Id\n", "source_key: Id\n    priority: 2\n");
    let outcome = compile(&with_second_source(&ranked));
    assert!(!outcome.warnings.iter().any(|d| d.code == "priority_tie"), "{:#?}", outcome.warnings);
    // A priority on the column counts too.
    let column = extra.replace("name: Name", "name: { from: Name, priority: 2 }");
    let outcome = compile(&with_second_source(&column));
    assert!(!outcome.warnings.iter().any(|d| d.code == "priority_tie"), "{:#?}", outcome.warnings);
}

#[test]
fn it_warns_when_an_identity_key_can_never_match() {
    let outcome = compile(&Inputs { bindings: Some(BINDINGS.replace("      vat: Vat\n", "")), ..inputs(BASE) });
    assert!(outcome.warnings.iter().any(|d| d.code == "identity_unbound"), "{:#?}", outcome.warnings);
    let outcome = compile(&Inputs { bindings: Some(BINDINGS.into()), ..inputs(BASE) });
    assert!(!outcome.warnings.iter().any(|d| d.code == "identity_unbound"), "{:#?}", outcome.warnings);
}

#[test]
fn bindings_link_exists() {
    binding_fails("supplier: { column: vendor_id }", "vendor: { column: vendor_id }", "unknown_target");
}

#[test]
fn bindings_link_matches_the_target_key() {
    binding_fails("order: { column: header_id }", "order: { columns: [header_id, position] }", "link_key_mismatch");
}

#[test]
fn bindings_live_mode_isnt_in_this_version() {
    binding_fails("object_type: Supplier", "object_type: Supplier\n    mode: live", "live_not_supported");
}

// Security requirements in the compiled model

fn model_of(ontology: &str) -> serde_json::Value {
    let outcome = compile(&inputs(ontology));
    assert!(outcome.ok, "{:#?}", outcome.errors);
    outcome.model.expect("a model")
}

fn requires(model: &serde_json::Value, ty: &str, section: &str, name: &str) -> (String, Vec<String>) {
    let need = &model["object_types"][ty][section][name]["requires"];
    let level = need["level"].as_str().unwrap_or_default().to_string();
    let compartments = need["compartments"].as_array().unwrap().iter().map(|c| c.as_str().unwrap().to_string()).collect();
    (level, compartments)
}

#[test]
fn a_property_adds_to_the_types_read() {
    let model = model_of(BASE);
    assert_eq!(requires(&model, "Order", "properties", "cost"), ("confidential".into(), vec!["finance".to_string(), "procurement".to_string()]));
    assert_eq!(requires(&model, "Order", "properties", "total"), ("internal".into(), vec!["procurement".to_string()]));
}

#[test]
fn a_function_needs_what_it_reads_through_other_functions() {
    let model = model_of(BASE);
    assert_eq!(requires(&model, "Order", "functions", "cost_share"), ("confidential".into(), vec!["finance".to_string(), "procurement".to_string()]));
}

#[test]
fn a_rule_needs_what_it_reads() {
    let broken = BASE.replace("when: \"status == 'open' && is_late\"", "when: \"cost_share > total\"");
    let model = model_of(&broken);
    assert_eq!(requires(&model, "Order", "rules", "overdue"), ("confidential".into(), vec!["finance".to_string(), "procurement".to_string()]));
}

fn with_line_count(line_section: impl Fn(&str) -> String) -> serde_json::Value {
    let at = BASE.find("  Line:").unwrap();
    let (head, tail) = BASE.split_at(at);
    let count = "      line_count:\n        returns: integer\n        expression: \"count(lines)\"\n        meaning: \"How many lines.\"\n      is_late:";
    model_of(&format!("{}{}", head.replace("      is_late:", count), line_section(tail)))
}

#[test]
fn reading_a_link_needs_what_its_far_end_needs() {
    let model = with_line_count(|line| {
        line.replace("read: { level: internal, compartments: [procurement] }", "read: { level: confidential, compartments: [procurement, finance] }")
    });
    assert_eq!(requires(&model, "Order", "functions", "line_count"), ("confidential".into(), vec!["finance".to_string(), "procurement".to_string()]));
}

#[test]
fn an_inverse_carries_its_links_requirement() {
    let model = with_line_count(|line| line.replace("      raise:", "      links:\n        order: { level: restricted }\n      raise:"));
    assert_eq!(requires(&model, "Order", "functions", "line_count"), ("restricted".into(), vec!["procurement".to_string()]));
}

#[test]
fn reading_source_missing_needs_what_its_record_needs() {
    let at = BASE.find("  Order:").unwrap();
    let (supplier, rest) = BASE.split_at(at);
    let gone = "      supplier_gone:
        returns: boolean
        expression: \"record('Supplier/1').source_missing\"
        meaning: \"Whether that supplier has gone.\"
      is_late:";
    let ontology = format!(
        "{}{}",
        supplier.replace("read: { level: internal, compartments: [procurement] }", "read: { level: confidential, compartments: [procurement] }"),
        rest.replace("      is_late:", gone),
    );
    assert_eq!(requires(&model_of(&ontology), "Order", "functions", "supplier_gone"), ("confidential".into(), vec!["procurement".to_string()]));
}

#[test]
fn the_version_changes_when_the_ontology_does() {
    let a = compile(&inputs(BASE)).version;
    let b = compile(&inputs(&BASE.replace("A firm we buy from.", "A firm we buy from, today."))).version;
    assert!(a.is_some() && b.is_some());
    assert_ne!(a, b);
}

#[test]
fn the_catalog_lists_metrics_and_actions() {
    let model = model_of(BASE);
    let catalog = model["catalog"].as_array().unwrap();
    assert!(catalog.iter().any(|e| e["kind"] == "metric" && e["name"] == "Order.total_spend" && e["aliases"][0] == "spend"));
    assert!(catalog.iter().any(|e| e["kind"] == "action" && e["name"] == "Order.chase"));
}

#[test]
fn the_catalog_lists_rules_and_both_sides_of_a_link() {
    let model = model_of(BASE);
    let catalog = model["catalog"].as_array().unwrap();
    assert!(catalog.iter().any(|e| e["kind"] == "rule" && e["name"] == "Order.overdue"));
    assert!(catalog.iter().any(|e| e["kind"] == "link" && e["name"] == "Order.supplier" && e["meaning"] == "Who we ordered from."));
    let inverse = catalog.iter().find(|e| e["name"] == "Supplier.orders").expect("the inverse");
    assert_eq!(inverse["kind"], "link");
    assert!(inverse["meaning"].as_str().unwrap().contains("Who we ordered from."), "{inverse}");
    // Reading the far side needs what the far type needs.
    assert_eq!(inverse["requires"]["compartments"][0], "procurement");
}

// The real files

#[test]
fn the_worked_example_compiles_clean() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/supply-chain");
    let outcome = compile(&read_dir(&dir).expect("the example"));
    assert!(outcome.ok, "{:#?}", outcome.errors);
    assert!(outcome.warnings.is_empty(), "{:#?}", outcome.warnings);
}

#[test]
fn the_adventureworks_draft_compiles() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/draft/output");
    let outcome = compile(&read_dir(&dir).expect("the draft"));
    assert!(outcome.ok, "{:#?}", outcome.errors);
}

#[test]
fn a_link_matched_on_a_property_needs_what_reading_the_property_needs() {
    // Reading which supplier an order is matched to on its VAT number tells the reader the supplier's VAT number.
    let ontology = changed("      read: { level: internal, compartments: [procurement] }\n  Order:", "      read: { level: internal, compartments: [procurement] }\n      properties:\n        vat: { level: restricted, compartments: [finance] }\n  Order:");
    let bindings = BINDINGS.replacen("      supplier: { column: vendor_id }", "      supplier: { column: vendor_vat, on: vat }", 1);
    let compiled = compile_full(&Inputs { bindings: Some(bindings), ..inputs(&ontology) }).unwrap_or_else(|o| panic!("{:#?}", o.errors));
    let inverse = compiled.model["catalog"].as_array().unwrap().iter().find(|e| e["name"] == "Supplier.orders").expect("the inverse is in the catalog");
    for need in [&compiled.model["object_types"]["Order"]["links"]["supplier"]["requires"], &inverse["requires"]] {
        assert_eq!(need["level"], "restricted", "{need}");
        let compartments: Vec<&str> = need["compartments"].as_array().unwrap().iter().filter_map(|c| c.as_str()).collect();
        assert!(compartments.contains(&"finance") && compartments.contains(&"procurement"), "{need}");
    }
    // Matched on its key, the link needs only what reading the supplier needs.
    let plain = compile_full(&Inputs { bindings: Some(BINDINGS.into()), ..inputs(&ontology) }).unwrap_or_else(|o| panic!("{:#?}", o.errors));
    assert_eq!(plain.model["object_types"]["Order"]["links"]["supplier"]["requires"]["level"], "internal");
}

// `reachable`: a chain of one type, followed a bounded number of steps.

/// The base, with a supplier that may have a parent, and `group` and `in_group` functions on Supplier.
fn with_parents(group: &str) -> String {
    BASE.replacen(
        "      remark: { type: text, meaning: \"A free-text remark.\" }\n",
        &format!(
            "      remark: {{ type: text, meaning: \"A free-text remark.\" }}
    links:
      parent: {{ to: Supplier, cardinality: one, inverse: subsidiaries, meaning: \"The supplier that owns this one.\" }}
    functions:
      group:
        returns: list
        of: Supplier
        expression: \"{group}\"
        meaning: \"The suppliers above this one.\"
      in_vat_group:
        returns: boolean
        expression: \"reachable(parent, 5).exists(s, s.vat == vat)\"
        meaning: \"A supplier above this one has its VAT number.\"
"
        ),
        1,
    )
}

#[test]
fn reachable_follows_a_link_or_a_function_to_the_same_type() {
    for group in ["reachable(parent, 4)", "reachable(subsidiaries, 10)"] {
        let outcome = compile(&inputs(&with_parents(group)));
        assert!(outcome.ok, "{group}: {:#?}", outcome.errors);
    }
    let through_a_function = with_parents("reachable(parent, 4)").replace("reachable(parent, 5).exists", "reachable(group, 3).exists");
    let outcome = compile(&inputs(&through_a_function));
    assert!(outcome.ok, "{:#?}", outcome.errors);
    // A function can't step through itself.
    let outcome = compile(&inputs(&with_parents("reachable(group, 2)")));
    assert!(codes(&outcome).contains(&"function_cycle".to_string()), "{:?}", codes(&outcome));
}

#[track_caller]
fn reachable_fails(group: &str, code: &str) {
    let outcome = compile(&inputs(&with_parents(group)));
    assert!(codes(&outcome).contains(&code.to_string()), "{group}: expected `{code}`, got {:?}", codes(&outcome));
    for d in &outcome.errors {
        assert!(!d.fix.is_empty(), "{} has no fix", d.code);
    }
}

#[test]
fn reachable_needs_a_step_to_the_same_type_and_a_bounded_number() {
    reachable_fails("reachable(orders, 3)", "reachable_step");
    reachable_fails("reachable(name, 3)", "reachable_step");
    reachable_fails("reachable(parent, 0)", "reachable_steps");
    reachable_fails("reachable(parent, 11)", "reachable_steps");
    reachable_fails("reachable(parent, vat)", "reachable_steps");
    reachable_fails("reachable(parent)", "wrong_arguments");
    reachable_fails("reachable(parent.parent, 3)", "wrong_arguments");
    reachable_fails("reachable(this, 3)", "wrong_arguments");
    reachable_fails("reachable(owner, 3)", "unknown_member");
    reachable_fails("subsidiaries.map(s, reachable(s, 2))", "wrong_arguments");
}

#[test]
fn a_set_function_reaches_through_a_record_function() {
    let metric = |expression: &str| {
        with_parents("reachable(parent, 4)").replace(
            "      in_vat_group:",
            &format!("      in_vat_groups:\n        over: set\n        returns: integer\n        expression: \"{expression}\"\n        meaning: \"How many are in a VAT group.\"\n      in_vat_group:"),
        )
    };
    let outcome = compile(&inputs(&metric("count(records.filter(s, reachable(parent, 3).exists(p, p.vat == s.vat)))")));
    let d = outcome.errors.iter().find(|d| d.code == "no_record").unwrap_or_else(|| panic!("{:?}", codes(&outcome)));
    assert!(d.fix.contains("record function"), "{}", d.fix);
    let outcome = compile(&inputs(&metric("count(records.filter(s, s.in_vat_group))")));
    assert!(outcome.ok, "{:#?}", outcome.errors);
}

#[test]
fn reachable_gives_a_list_of_its_own_type() {
    let ontology = with_parents("reachable(parent, 4)")
        .replace("reachable(parent, 5).exists(s, s.vat == vat)", "reachable(parent, 5).map(s, s.vat).exists(v, v == vat)");
    let outcome = compile(&inputs(&ontology));
    assert!(outcome.ok, "{:#?}", outcome.errors);
    // It's records, not one record, so a property can't be compared with it directly.
    let wrong = with_parents("reachable(parent, 4)").replace("reachable(parent, 5).exists(s, s.vat == vat)", "reachable(parent, 5) == parent");
    assert!(!compile(&inputs(&wrong)).ok);
}

#[test]
fn reachable_needs_what_its_step_needs() {
    let ontology = with_parents("reachable(parent, 4)").replace(
        "      read: { level: internal, compartments: [procurement] }\n  Order:",
        "      read: { level: internal, compartments: [procurement] }\n      links:\n        parent: { level: confidential, compartments: [finance] }\n  Order:",
    );
    let model = model_of(&ontology);
    assert_eq!(requires(&model, "Supplier", "functions", "group"), ("confidential".into(), vec!["finance".to_string(), "procurement".to_string()]));
    assert_eq!(requires(&model, "Supplier", "functions", "in_vat_group"), ("confidential".into(), vec!["finance".to_string(), "procurement".to_string()]));
}

#[test]
fn a_raise_condition_cant_use_reachable() {
    let ontology = with_parents("reachable(parent, 4)").replacen(
        "      read: { level: internal, compartments: [procurement] }\n  Order:",
        "      read: { level: internal, compartments: [procurement] }\n      raise:\n        - when: \"in_vat_group\"\n          to: restricted\n  Order:",
        1,
    );
    let outcome = compile(&inputs(&ontology));
    assert!(codes(&outcome).contains(&"raise_follows_link".to_string()), "{:?}", codes(&outcome));
}

// Thresholds and a rule's own security

const OVERDUE: &str = "        suggests: [chase]\n        meaning: \"It's late.\"\n";

/// The base with one more rule on Order, written after `overdue`.
fn with_rule(rule: &str) -> String {
    changed(OVERDUE, &format!("{OVERDUE}{rule}"))
}

const SPENDERS: &str = "      big_spenders:\n        kind: threshold\n        measure: total_spend\n        by: supplier.name\n        where: \"status == 'open'\"\n        above: 10000\n        severity: medium\n        meaning: \"A supplier's open orders are worth more than we planned for.\"\n";

#[test]
fn a_threshold_watches_a_metric_by_group() {
    let model = model_of(&with_rule(SPENDERS));
    let rule = &model["object_types"]["Order"]["rules"]["big_spenders"];
    assert_eq!(rule["kind"], "threshold");
    assert_eq!(rule["measure"], "total_spend");
    assert_eq!(rule["by"], "supplier.name");
    assert_eq!(rule["where"], "status == 'open'");
    assert_eq!(rule["above"], 10000.0);
    assert!(rule["below"].is_null());
    // It reads the metric, the path it groups by and its condition.
    let reads: Vec<String> = rule["reads"].as_array().unwrap().iter().map(|r| r.as_str().unwrap_or_default().to_string()).collect();
    for read in ["Order.total_spend", "Order.supplier", "Supplier.name", "Order.status"] {
        assert!(reads.contains(&read.to_string()), "{read} isn't in {reads:?}");
    }
    assert_eq!(requires(&model, "Order", "rules", "big_spenders"), ("internal".into(), vec!["procurement".to_string()]));
    // A flag's model reads as it always has, with nothing a threshold adds.
    assert!(model["object_types"]["Order"]["rules"]["overdue"].get("measure").is_none());
}

#[test]
fn a_threshold_needs_what_its_metric_and_group_need() {
    let costly = SPENDERS.replace("measure: total_spend", "measure: cost_total").replace("by: supplier.name", "by: status");
    let ontology = with_rule(&costly).replacen(
        "      total_spend:\n",
        "      cost_total:\n        over: set\n        returns: money\n        expression: \"sum(records.map(o, o.cost))\"\n        meaning: \"What these orders cost us.\"\n      total_spend:\n",
        1,
    );
    let model = model_of(&ontology);
    assert_eq!(requires(&model, "Order", "rules", "big_spenders"), ("confidential".into(), vec!["finance".to_string(), "procurement".to_string()]));
}

#[test]
fn a_threshold_can_go_below_and_without_a_group() {
    let falling = "      quiet:\n        kind: threshold\n        measure: total_spend\n        below: 100\n        severity: low\n        meaning: \"We've nearly stopped ordering.\"\n";
    let model = model_of(&with_rule(falling));
    assert_eq!(model["object_types"]["Order"]["rules"]["quiet"]["below"], 100.0);
}

#[test]
fn a_threshold_is_checked() {
    let cases: [(&str, &str, &str); 10] = [
        ("measure: total_spend", "", "missing_key"),
        ("measure: total_spend", "measure: spending", "unknown_member"),
        ("measure: total_spend", "measure: days_late", "not_a_metric"),
        ("above: 10000", "", "missing_key"),
        ("above: 10000", "above: 10000\n        below: 5", "wrong_rule_key"),
        ("above: 10000", "above: lots", "wrong_shape"),
        ("by: supplier.name", "by: supplier.remark", "bad_by"),
        ("by: supplier.name", "by: lines", "bad_by"),
        ("by: supplier.name", "by: supplier.nmae", "unknown_member"),
        ("severity: medium", "severity: medium\n        when: \"is_late\"", "wrong_rule_key"),
    ];
    for (from, to, code) in cases {
        let rule = SPENDERS.replacen(&format!("        {from}\n"), &if to.is_empty() { String::new() } else { format!("        {to}\n") }, 1);
        assert_ne!(rule, SPENDERS, "the case doesn't change the rule: {from}");
        let outcome = compile(&inputs(&with_rule(&rule)));
        assert!(codes(&outcome).contains(&code.to_string()), "{from} -> {to}: expected `{code}`, got {:?}", codes(&outcome));
        for d in &outcome.errors {
            assert!(!d.fix.is_empty(), "{} has no fix", d.code);
        }
    }
    let where_not_boolean = SPENDERS.replace("where: \"status == 'open'\"", "where: \"total\"");
    assert!(codes(&compile(&inputs(&with_rule(&where_not_boolean)))).contains(&"not_boolean".to_string()));
    let suggesting = SPENDERS.replace("severity: medium", "severity: medium\n        suggests: [chase]");
    assert!(codes(&compile(&inputs(&with_rule(&suggesting)))).contains(&"wrong_rule_key".to_string()));
}

#[test]
fn a_flag_or_an_invariant_cant_take_a_thresholds_keys() {
    fails("        when: \"status == 'open' && is_late\"\n", "        when: \"status == 'open' && is_late\"\n        above: 3\n", "wrong_rule_key");
    fails("        must: \"promised_on >= placed_on\"\n", "        must: \"promised_on >= placed_on\"\n        measure: total_spend\n", "wrong_rule_key");
}

const ORDER_SECURITY: &str = "      read: { level: internal, compartments: [procurement] }\n      properties:\n        cost: { level: confidential, compartments: [finance] }\n";

#[test]
fn a_rule_can_need_more_than_it_reads() {
    let ontology = changed(ORDER_SECURITY, &format!("{ORDER_SECURITY}      rules:\n        overdue: {{ level: confidential, compartments: [finance] }}\n"));
    let model = model_of(&ontology);
    assert_eq!(requires(&model, "Order", "rules", "overdue"), ("confidential".into(), vec!["finance".to_string(), "procurement".to_string()]));
    // The other rule needs what it reads, as before.
    assert_eq!(requires(&model, "Order", "rules", "promised_after_placed"), ("internal".into(), vec!["procurement".to_string()]));
}

#[test]
fn a_rule_without_its_own_security_needs_what_it_reads() {
    let model = model_of(BASE);
    assert_eq!(requires(&model, "Order", "rules", "overdue"), ("internal".into(), vec!["procurement".to_string()]));
}

#[test]
fn a_rules_security_is_checked() {
    fails(ORDER_SECURITY, &format!("{ORDER_SECURITY}      rules:\n        overdew: {{ level: confidential }}\n"), "unknown_member");
    fails(ORDER_SECURITY, &format!("{ORDER_SECURITY}      rules:\n        overdue: {{ level: public }}\n"), "part_below_read");
    fails(ORDER_SECURITY, &format!("{ORDER_SECURITY}      rules:\n        overdue: {{ level: secret }}\n"), "unknown_level");
}

// A flag's value

#[test]
fn a_flag_can_say_whats_at_stake() {
    let ontology = changed("        suggests: [chase]
", "        suggests: [chase]
        value: \"total\"
");
    let model = model_of(&ontology);
    let value = &model["object_types"]["Order"]["rules"]["overdue"]["value"];
    assert_eq!(value["expression"], "total");
    assert_eq!(value["reads"], serde_json::json!(["Order.total"]));
    assert_eq!(value["requires"]["level"], "internal");
    // A rule without one reads as it always has.
    assert!(model["object_types"]["Order"]["rules"]["promised_after_placed"].get("value").is_none());
}

#[test]
fn a_flags_value_needs_what_it_reads_and_the_flag_doesnt() {
    let model = model_of(&changed("        suggests: [chase]
", "        suggests: [chase]
        value: \"cost_share\"
"));
    let rule = &model["object_types"]["Order"]["rules"]["overdue"];
    // The value reads the cost, which only finance may read.
    assert_eq!(rule["value"]["requires"]["level"], "confidential");
    assert_eq!(rule["value"]["requires"]["compartments"], serde_json::json!(["finance", "procurement"]));
    // The flag itself needs no more than it did.
    assert_eq!(requires(&model, "Order", "rules", "overdue"), ("internal".into(), vec!["procurement".to_string()]));
}

#[test]
fn a_value_is_checked() {
    fails("        suggests: [chase]
", "        suggests: [chase]
        value: \"status\"
", "not_a_number");
    fails("        suggests: [chase]
", "        suggests: [chase]
        value: \"totl\"
", "unknown_member");
    fails("        must: \"promised_on >= placed_on\"
", "        must: \"promised_on >= placed_on\"
        value: \"total\"
", "wrong_rule_key");
}

#[test]
fn a_property_can_say_it_holds_personal_data() {
    let personal = changed(r#"vat: { type: string, search: exact, meaning: "Its VAT number." }"#, r#"vat: { type: string, search: exact, personal: true, meaning: "Its VAT number." }"#);
    let compiled = compile_full(&inputs(&personal)).unwrap_or_else(|o| panic!("{:#?}", o.errors));
    let supplier = &compiled.ontology.object_types["Supplier"];
    assert!(supplier.properties["vat"].personal);
    assert!(!supplier.properties["name"].personal, "a property isn't personal unless it says so");
    let catalog = compiled.model["object_types"]["Supplier"]["properties"]["vat"]["personal"].clone();
    assert_eq!(catalog, serde_json::json!(true), "{}", compiled.model["object_types"]["Supplier"]);
    fails(r#"vat: { type: string, search: exact, meaning: "Its VAT number." }"#, r#"vat: { type: string, search: exact, personal: "yes", meaning: "Its VAT number." }"#, "wrong_shape");
}
