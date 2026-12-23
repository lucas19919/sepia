# The ontology language

One YAML file says what a firm's things are, how they connect, what must be true of them, what can be done to them, and
who may see or do each of those. [`SPEC.md`](SPEC.md) is the language, and this crate compiles it.

## The compiler

Checks an ontology against `SPEC.md`, works out its security requirements, and produces a versioned
model for the engine to run.

```bash
cargo run -p sepia-ontology -- compile crates/ontology/examples/supply-chain --out model.json
```

The folder holds `ontology.yaml`, and optionally `bindings.yaml` and `connectors/<system>.yaml`.

It prints one line of JSON and exits 1 if there are errors:

```json
{"ok":false,"version":null,"errors":[{"code":"unknown_member","path":"object_types.Shipment.functions.days_until_arrival.expression","message":"Shipment has no member `etaa`.","fix":"Did you mean `eta`?"}],"warnings":[]}
```

Every problem is reported in one run, each with where it is and how to fix it, so an AI can correct its
own draft from the errors alone.

## What it does

- **Checks** the shape of each file and every rule in spec section 15.
- **Type-checks** each CEL expression against the ontology.
- **Works out** what clearance each property, link, function, rule and action needs, including through
  other functions and links, and enforces the writing-down rule.
- **Produces** the model: everything above, plus the catalog that model search and the agent toolkit read.

## What it doesn't do yet

- **SQL:** bindings' `sql` and `query` are stored but not parsed, because they'd need the source's real
  schema. CEL is translated to SQL in `crates/query`.
- **Comparing versions:** it doesn't report what a new version breaks against the active one.
- **Line numbers:** errors give a path into the file, not a line.
- **All of CEL:** the parser covers what spec section 5 allows, and isn't a full CEL implementation.

## Tests

```bash
cargo test -p sepia-ontology
```

`tests/rules.rs` has one broken ontology per validity rule, each naming the error it must produce, and
compiles the worked example and the AdventureWorks draft.

Two more tests are for a fresh AI with no other context, and need no code. **Act:** give it
`examples/supply-chain/ontology.yaml`, `tests/act/toolkit.md` and `tests/act/scenarios.md`, and compare its answers with
`tests/act/expected.md`, which it must not see. **Draft:** give it `SPEC.md`, `tests/draft/schema.sql` and
`tests/draft/task.md`.
