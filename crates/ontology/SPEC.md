# The Sepia ontology language

Version 0.2, draft.

A file says which version it's written in. `0.2` adds what an app means to what its things are: how an action waits,
freezes, numbers, renders, files and deletes, and the pages people outside may open (section 8), a type's icon
(section 2), the standard interfaces (section 10), a source's level floor (section 13), and the capabilities a file
needs (section 14). A file written for `0.1` compiles exactly as it always did, so an older published version, or a
rollback to one, keeps working. What `0.2` adds is refused in a `0.1` file, with the fix of saying `0.2`.

An ontology is one YAML file that says what a firm's things are, how they connect, what can be
worked out about them, what must be true of them, what can be done to them, and who may see or do
each of those. AI writes it, people review it, and the compiler checks it. The language holds no
business concepts of its own.

An agent reads the ontology as its interface, so meaning is part of the language and not
documentation about it.

## 1. The file

```yaml
language: "0.2"
levels: [public, internal, confidential, restricted]   # lowest to highest
compartments: [procurement, finance, hr]
needs_capability: [mailbox]          # section 14
optional_capability: [blob_store]
capabilities: { ... }    # section 14
interfaces: { ... }      # section 10
documents: { ... }       # section 11
object_types: { ... }    # section 2
```

| Key | Required | What it is |
|---|---|---|
| `language` | yes | The language version, `"0.1"` or `"0.2"` |
| `levels` | yes | Security levels, lowest first |
| `compartments` | no | Need-to-know groups, in no order |
| `needs_capability` | no | Capabilities that must be connected for this to work (`0.2`) |
| `optional_capability` | no | Capabilities it uses when they're connected (`0.2`) |
| `capabilities` | no | Capabilities this file adds to the standard ones (`0.2`) |
| `interfaces` | no | Shapes that several object types share |
| `documents` | no | The document kinds this firm has |
| `object_types` | yes | Everything else |

Object types and interfaces are named in `PascalCase`, everything else in `snake_case`. An unknown
key anywhere is an error.

## 2. Object types

An object type describes one kind of thing, such as a supplier, or one kind of event, such as a
shipment. Everything about it sits on it.

```yaml
object_types:
  Supplier:
    meaning: "A firm we buy from. One legal entity, however many systems list it."
    aliases: [vendor, creditor, Lieferant]
    title: name
    icon: building
    key_properties: [country, on_hold]
    shows_first:
      parts: [measures, signals]
      measures: [days_to_pay, open_order_count]
    when: { from: onboarded_on, to: offboarded_on }
    identity:
      - [vat_number]
      - [duns_number]
    implements: []
    properties: { ... }
    links: { ... }
    functions: { ... }
    rules: { ... }
    actions: { ... }
    security: { ... }
    tests: [ ... ]
```

| Key | Required | What it is |
|---|---|---|
| `meaning` | yes | What one of these is, in a sentence or two |
| `aliases` | no | Other words people and systems use for it |
| `title` | yes | The property or record function that names a record |
| `icon` | no | The icon people's screens draw for it, as one word, below (`0.2`) |
| `key_properties` | no | The properties or record functions shown first, at most five |
| `shows_first` | no | What a person's page for one record shows first, below |
| `when` | no | When one of these happened: a moment or a span, below |
| `identity` | no | Keys that say two records are the same thing |
| `implements` | no | Interfaces this type implements |
| `properties` | yes | Section 3 |
| `links` | no | Section 4 |
| `functions` | no | Section 6 |
| `rules` | no | Section 7 |
| `actions` | no | Section 8 |
| `security` | yes | Section 9 |
| `tests` | no | Section 12 |

**Shows first.** A person meets one record on a page made from its parts: identity, then values, links,
measures, signals, history and actions. `shows_first` says which of those parts that page puts first, after
identity, which always leads, and which of the type's record functions it shows first as measures, at most five.
An invoice can lead with its signals and a vessel with its links, with nothing built for either. The parts it
doesn't name follow in Sepia's default order, and a type without it gets that order. It only shapes what a person
reads first. What an agent reads, and in which parts, is the agent's to ask for, so it doesn't follow this.

| Key | What it is |
|---|---|
| `parts` | Parts of the record, in the order they come first: `values`, `links`, `measures`, `signals`, `history` and `actions`, each once |
| `measures` | Record functions of this type, each once, at most five. Not metrics, which work on many records, and not properties, which the values already show |

**Icon.** `icon` names the icon a person's screens draw beside the type, wherever it's listed, as one word in
lowercase letters with underscores between parts: `icon: ship`, `icon: file_invoice`. It only shapes what a person
sees. The language keeps no list of icons, because which ones there are is up to whatever draws them. One that
doesn't have the icon named draws the type as it draws a type without `icon`.

**When.** `when` says when a record happened, so anything that draws records in time, such as a timeline, knows
what's a moment and what's a span, with nothing built for a type. A moment names one `date` or `timestamp`, a
property or a record function: `when: happened_at`. A span names two, where it starts and where it ends:
`when: { from: loaded_on, to: discharged_on }`. A record whose end is empty is still going, and one whose start is
empty isn't placed in time. A type without `when` isn't drawn in time, though its dates can still be read and
compared. Who may read a record's time is who may read the members it names.

A type's properties, links, inverses, functions, rules and actions share one set of names, so a bare
name in an expression is never ambiguous. Anything with a `meaning` can also have `aliases`.

Every bound type also has a built-in boolean, `source_missing`, which section 13 explains.

**Identity.** `identity` is a list of keys, and each key is a list of properties. Two source rows are
the same thing when they hold equal, non-null values for every property of any one key, and that carries
through: if A matches B and B matches C, all three are one record. If the rows of one record then hold
two different full values for any key, the keys disagree, so the match isn't sure and all its rows go to
quarantine. Similar values never match. Without `identity`, each source record is its own object.

A merged record keeps the ID of its oldest record, an old ID still finds it, and links keep working. A
merge stands once it's made: if its rows later disagree, they go to quarantine, and the record keeps its
last good values.

## 3. Properties

```yaml
properties:
  payment_terms:
    type: integer
    unit: days
    meaning: "Days we have to pay an invoice."
    aliases: [net days, ZTERM]
    search: none
    required: false
```

| Key | Required | What it is |
|---|---|---|
| `type` | yes | One of the types below |
| `meaning` | yes | What the value means |
| `unit` | no | The unit of a number, such as `days` or `pieces` |
| `aliases` | no | Other words for it |
| `search` | no | `none` (default), `exact` or `semantic` |
| `required` | no | A record without a value is invalid; default `false` |
| `values` | for `enum` | The allowed values |
| `of` | for `list` | The type of each item |
| `personal` | no | It holds a person's personal data; default `false` |

| Type | Holds |
|---|---|
| `string` | A short value, such as a name or a code |
| `text` | Free text, which is always untrusted (section 9) |
| `integer`, `decimal` | Numbers |
| `boolean` | True or false |
| `date`, `timestamp` | A day, or a moment in UTC |
| `money` | An amount and a currency |
| `place` | Where something is: a latitude and a longitude |
| `enum` | One of `values` |
| `list` | Several values of the type in `of` |

An enum's `values` is a list of names, or a map of each name to its meaning.

A `place` is a point on the earth, as a latitude and a longitude in decimal degrees (WGS 84), written with a comma
between them, latitude first: `"35.21,24.07"`. North and east are positive. A binding gives it from one column
holding that text, or makes it with `sql`, such as `{ sql: "lat || ',' || lon" }`. A value that isn't a place, or
is off the earth, is read as empty. Any model can say what goes on a map this way, with nothing built for a type.
A place is only compared with `null`: where something is goes on a map, not into logic, so it can't be ordered,
computed with or compared with another place in this version. Who may read it is set like any property's, and
a place someone may not read isn't drawn for them.

`unit` is free text that people and agents read, and the compiler doesn't compare units. A property has
one unit. Where a source's unit varies by row, the binding converts it. If it can't be converted, leave
`unit` off and hold the unit in a property of its own, because the numbers don't mix safely.

`search: exact` finds a value only by exact match, which suits IDs. `search: semantic` adds keyword
and vector search. A type's `title` is always searchable by exact match and keyword, whatever its
`search` says.

`personal: true` says a property holds a person's personal data, such as their name, email, phone, address or
notes about them. When a person asks to be forgotten, erasing them blanks these properties on their records and in
every version of their history, and leaves the rest. Which properties are personal is the model's to say, so
nothing outside it needs to know a business.

Every change to a property is kept from the first sync, so history is not declared.

## 4. Links

```yaml
links:
  order:
    to: PurchaseOrder
    cardinality: one
    inverse: shipments
    inverse_cardinality: many
    required: true
    meaning: "The order this shipment fulfils."
```

| Key | Required | What it is |
|---|---|---|
| `to` | yes | The object type at the other end, or `Document` |
| `cardinality` | yes | `one` (at most one record) or `many` |
| `inverse` | yes | The name of this link as seen from the other end |
| `inverse_cardinality` | no | `one` or `many`; default `many` |
| `required` | no | A record must have a linked record; default `false` |
| `meaning` | yes | What the connection means |

A link is declared once, on either type, and its `inverse` then exists on the other type without
being declared. A link holds no data of its own. A relationship with its own data is an object type,
such as an order line between an order and a part.

## 5. The logic language

Every `expression`, `must`, `when` and `allowed_if`, and every value in `set`, `with`, `link` and
`for_each`, is written in [CEL](https://cel.dev). CEL has no loops or side effects and always
finishes, so an expression can only work something out. It can never change anything.

**What an expression can name:**

| Name | Means |
|---|---|
| A property | Its value on this record |
| A record function | Its result on this record |
| A `one` link | The linked record, as in `order.promised_date`. An empty link gives `null` |
| A `many` link | The list of linked records. Following a link through a list flattens it, as in `orders.shipments` |
| `this` | This record |
| `params.x` | An action's parameter, in that action only |
| `records` | The filtered set of this type, in a set function only. It works like a `many` link, as in `records.lines` |

Rules can't be named in expressions. To share logic between a rule and something else, put it in a
function. Inside `map`, `filter`, `exists` and `all`, a bare name still means this record, unless the
lambda's own variable has that name.

**From standard CEL:** the usual operators, including `+` on strings, `in`, the ternary `a ? b : c`,
`size`, `contains`, `startsWith`, `endsWith`, `matches`, and the macros `map`, `filter`, `exists` and
`all`, as in `order.lines.exists(l, l.part.stock_cover < days_until_arrival)`. These can nest, and a
filtered list of records still follows links. Enum values compare as strings. `0.1` is a decimal. CEL's
own duration type isn't used.

**Functions Sepia adds:**

| Function | Returns |
|---|---|
| `today()`, `now()` | The current date, or moment, in UTC |
| `date("2026-07-01")`, `date(t)` | That date, or the UTC date of timestamp `t` |
| `month(d)`, `year(d)` | The first day of the month or year `d` falls in, to group by. A timestamp counts as its UTC date |
| `money(500, "EUR")` | That amount |
| `record("Supplier/102")` | That record |
| `days_between(a, b)` | Whole calendar days from `a` to `b`, negative if `b` is earlier. A timestamp counts as its UTC date |
| `add_days(d, n)` | The date `n` days after `d` |
| `min(a, b)`, `max(a, b)` | The smaller or larger number, date or money, or `null` if either is `null` |
| `min(list)`, `max(list)` | The smallest or largest item, ignoring nulls. An empty list gives `null` |
| `sum(list)` | The total, ignoring nulls, of the items' type. Nothing to add gives `0`, or `null` for money |
| `avg(list)` | The average as a decimal, ignoring nulls. Nothing to average gives `null` |
| `count(list)` | How many items, as an integer |
| `distinct(list)` | The list without repeats. Following links through a list keeps repeats |
| `round(x, digits)` | `x` rounded, as a decimal |
| `previous(property)` | The value before this action ran, in an `undo` only |
| `reachable(step, n)` | The records of this record's type that `step` leads to in 1 to `n` steps, each once, without this record |

Unless the table says otherwise, these return `null` when given `null`.

**Chains.** `reachable` follows a chain of one type, such as companies that own companies, when the chain's
length isn't known. `step` is a link or record function of this record, named bare, that gives one record or a
list of records of this record's own type, and `n` is a whole number from 1 to 10, written as a number:

```yaml
exposed:
  returns: boolean
  expression: "flagged_here || reachable(controlling_owners, 6).exists(c, c.flagged_here)"
  meaning: "This company, or one that controls it through up to six companies, is listed."
```

A chain longer than `n` steps is cut off at `n`. A chain that comes back on itself ends where it repeats. It starts from this record, so a set function uses it through a record function, as in
`records.filter(c, c.exposed)`.

**Comparing.** Integers and decimals mix freely, and a calculation with a decimal gives a decimal.
Division always gives a decimal. Two records are equal when they're the same record, as in
`supplier == record("Supplier/102")`, and `!=` is the opposite. A date and a timestamp compare by the
timestamp's UTC date.

**Missing values.** A missing value is `null`, and `null` fits any type. Comparing or calculating with
`null` gives `null`, except `x == null` and `x != null`, which test for it. Following a property, function
or `one` link from `null` gives `null`, and following a `many` link from `null` gives an empty list.
Dividing by zero gives `null`. In logic, `false && null` is `false` and `true || null` is `true`, and other
combinations with `null` give `null`. A ternary with a `null` condition takes its second branch. What a
`null` result then does depends on where it is:

| Where | A `null` result means |
|---|---|
| A flag's `when` | No flag |
| An invariant's `must` | Passes |
| An action's `allowed_if` | Not allowed |
| A security `raise` | Raised |
| A `filter`, `exists` or `all` condition | False for that item |

**Money.** Amounts in the same currency add and compare, and an amount can be multiplied by a number.
Mixing currencies gives `null`, because conversion isn't in this version.

## 6. Functions

A function works something out and never changes anything. Functions take no arguments.

```yaml
functions:
  days_late:
    returns: integer
    unit: days
    expression: "max(0, days_between(order.promised_date, eta))"
    meaning: "How far the expected arrival is past the promised date."
  total_spend:
    over: set
    returns: money
    expression: "sum(records.filter(o, o.status != 'cancelled').map(o, o.net_total))"
    meaning: "The value of these orders, excluding tax and cancelled orders."
    aliases: [spend, purchase volume]
```

| Key | Required | What it is |
|---|---|---|
| `returns` | yes | A property type or an object type |
| `of` | for `list` | The type of each item, which can be an object type |
| `expression` | yes | CEL |
| `meaning` | yes | What the result means |
| `over` | no | `record` (default), or `set` for a metric |
| `unit`, `aliases` | no | As on properties |

A function can return records, as in `returns: list` with `of: WorkOrder`, and an action's `context` can
name it, so an agent sees only the records that matter.

A record function works on one record. A set function is a governed metric: it runs over whatever
records the caller filters to, and can be grouped by any property or any path of `one` links, such as
`order.supplier`. A metric only counts records the actor may read, and its answer always says so.

## 7. Rules

A rule says what must be true, or what someone should look at. Rules never change data.

```yaml
rules:
  promised_after_placed:
    kind: invariant
    must: "promised_date >= placed_on"
    meaning: "An order can't be promised before it was placed."
  threatens_production:
    kind: flag
    when: "status != 'arrived' && runs_out_first"
    severity: high
    suggests: [expedite]
    meaning: "A part on this order runs out before the goods arrive, so production stops."
```

| Key | Required | What it is |
|---|---|---|
| `kind` | yes | `invariant`, `flag` or `threshold` |
| `meaning` | yes | Why this rule exists |
| `must` | for invariants | CEL that must hold |
| `when` | for flags | CEL that raises the flag when true |
| `severity` | for flags and thresholds | See below |
| `suggests` | no | Actions of this type that may fit, for flags |
| `value` | no | For flags: CEL giving a number, what's at stake on the record |
| `measure` | for thresholds | A metric of this type, which gives a number |
| `above`, `below` | for thresholds | The line, a number. A threshold has one of them |
| `by` | no | For thresholds: a property, or a path of `one` links, to group the records by |
| `where` | no | For thresholds: CEL on one record, picking the records the metric counts |

| Severity | Means |
|---|---|
| `low` | Worth a look when someone has time |
| `medium` | Someone should deal with it soon |
| `high` | It will stop operations or cost money if nobody acts |

**Invariants** are checked whenever a record they read changes. An action that would break one is
refused. A source row that breaks one goes to quarantine, because Sepia can't refuse what a source
system already says. If a linked record's change is what breaks it, that change's row is the one
quarantined.

**Flags** are checked whenever a record they read changes, including through functions and links, and at
least daily when they depend on the date. There is one open flag per rule and record, however many
times the condition is checked, and it closes when the condition stops being true. A flag only reports:
an agent or a person decides what to do.

A flag's condition describes one of two things, and its `meaning` should say which:

- **A problem,** which stays open until it's really gone, even after someone has acted. The example
  above stays open after an expedite, because production is still at risk.
- **A task,** which closes once it's done, such as "nobody has asked for a new date today".

A flag's `value` says what's at stake on its record, such as an invoice's outstanding amount or a
shipment's cargo value, so flags can be ranked and summed by it. It's worked out on the record, like a
function, and must give an integer, a decimal or money. Reading a flag doesn't need what its value reads:
whoever can't read the value still sees the flag, without it.

```yaml
rules:
  overdue:
    kind: flag
    when: "is_overdue"
    severity: medium
    value: "outstanding"
    meaning: "The invoice is past its due date and not fully paid."
```

A flag raised by hand, through the agent toolkit, has no condition, so it stays open until a person
closes it. A `rejected` call raises the built-in flag `action_rejected`, with severity `high`.

**Thresholds** watch a number rather than a record. A threshold works out its `measure` over the records
`where` picks, once for each group `by` makes, or once for all of them without `by`, and raises a flag on a
group while its value is past the line: over `above`, or under `below`. It's checked when flags are, and
there is one open flag per rule and group. It closes when the value is back on the line or behind it.

```yaml
rules:
  slow_to_pay:
    kind: threshold
    measure: days_to_get_paid
    by: customer.segment
    above: 55
    severity: medium
    meaning: "A segment takes more than 55 days on average to pay us."
```

A threshold is worked out at its own requirement (section 9), counting only the records an actor with
exactly that clearance could read, and a group whose key is a record it couldn't read isn't a group of its
own. So whoever may see its flag could have worked out the same number, and when it opens or closes says
nothing about records above them. It can't suggest actions, because it's about a group, not a record.

## 8. Actions

Actions are the only way anything changes.

```yaml
actions:
  expedite:
    meaning: "Pay the carrier to speed this shipment up."
    use_when: "A part on the order runs out before the goods arrive."
    context: [days_until_arrival, eta, order.net_total, order.supplier.reliability, order.lines.part.stock_cover]
    params:
      budget:
        type: money
        meaning: "The most we will pay."
    allowed_if: "status != 'arrived' && expedite_accepted_at == null && params.budget <= order.net_total * 0.05"
    effects:
      - call: carrier.expedite
        with: { tracking_number: tracking_number, budget: params.budget }
    on_done:
      - set: { expedite_accepted_at: now(), expedite_budget: params.budget }
    undo: irreversible
```

| Key | Required | What it is |
|---|---|---|
| `meaning` | yes | What the action does |
| `use_when` | yes | When it's the right thing to do |
| `context` | yes | What to read before deciding: properties, functions and link paths |
| `params` | no | Inputs, each with the keys below |
| `allowed_if` | no | CEL that must hold when the action runs |
| `target` | no | `record` (default), or `none` for an action that creates a record |
| `effects` | yes | What it does |
| `on_done` | no | Local changes to apply once a call succeeds; only with a call |
| `undo` | yes | `irreversible`, or `{ action: name, with: { ... } }` |
| `delay_seconds` | no | How long a run that needs no approval waits before it goes ahead (`0.2`) |
| `freeze` | no | Running it freezes the record (`0.2`) |
| `sequence` | no | Running it numbers the record, without gaps (`0.2`) |
| `render` | no | Running it makes the record's document (`0.2`) |
| `archive_to` | no | The capability the document is filed in (`0.2`) |
| `public` | no | A page people without an account open to run it (`0.2`) |

**Parameter keys:** `type` and `meaning` (required), `required` (default `true`), and `unit`, `values`,
`of` and `security: { level, compartments }` as needed. Any property type works.

**Context** shows the value of each item. An item that gives records shows each one's `title` and
`key_properties`, so choose those with this in mind. A path can continue through a list of records, as in
`at_risk_orders.promised_date`, to show one more field.

`allowed_if` is a hard limit that the engine enforces, when the action is proposed, when it's approved,
and before it's sent. `use_when` is judgement that the agent or person applies. Nobody's request can
override `allowed_if`, so a limit someone should be able to lift needs a separate action.

**Effects:**

| Effect | Does |
|---|---|
| `set: { property: value, ... }` | Changes one or more properties of the target. A bare `null` clears a property that isn't required |
| `link: { link_name: value }` | Adds a linked record |
| `unlink: { link_name: value }` | Removes a linked record |
| `create: Type` with `set` and `link` | Creates a record, as in `link: { order: this }` to link it to the target |
| `call: system.operation` with `with: { ... }` | Calls an external system (section 14) |
| `for_each: path` with `set: { ... }` | Changes every record reached by following a link |
| `delete: record` | Deletes one record, such as `this` or `params.line` (`0.2`) |

Values are CEL. Where the target is an enum, a bare value name also works, as in
`set: { status: arrived }`. A value that works out to `null` clears the property, like a bare `null`. In
`with`, `null` leaves an optional parameter out, and if a required parameter is `null`, the action is
refused.
In `on_done`, `params` still holds the values from when the action was proposed, and `result` holds what
the call returned, as declared in the profile.

**How an action runs:**

- **Without a call,** all its effects apply in one transaction.
- **With a call,** `effects` holds only that one call, and local changes go in `on_done`. The run and
  its outgoing call are saved in one transaction, and an outbox worker sends the call while the record
  shows as pending. The result is one of:
  - `done`: `on_done` applies.
  - `rejected`: nothing changes, and a flag is raised.
  - `unknown`: nothing changes, and a person decides. It's never retried automatically.
- **Only one at a time.** While a run waits for approval, is pending, or has an `unknown` result that
  nobody has settled, the same action on the same record is refused. That's what stops a double payment.

**Undo.** `undo` names the action that reverses this one, with values worked out when this action
runs, and `previous(property)` gives the value before it ran. An action may undo itself, and two actions
may undo each other. An undo is an ordinary action, so its `allowed_if`, `run` and `eyes` apply.
`irreversible` means there's no such action.

**Guarding against repeats.** A property that a source system owns will be overwritten by the next
sync, so an action shouldn't record its own outcome there. Record it in a property with no binding,
such as `expedite_accepted_at`, and test that property in `allowed_if`, so the action can't run twice.

**Deleting.** `delete` takes one record, worked out like any value. The record no longer comes back from a read,
and it's kept in history with who deleted it and when, so it can still be shown as it was. A frozen record, or a part
frozen with one, is never deleted: the engine refuses the run. A record a source fills comes back with the next sync,
which the compiler warns about, so delete it in the source with a `call` instead. A document isn't deleted by an
action.

**Waiting.** `delay_seconds` lets routine work go ahead without a click, but not at once. A run that needs no
approval waits this long first, from 10 seconds to a day, and anyone who may run the action may stop it until then.
A run that needs approval still needs it, and goes ahead once it has it. What it does was worked out when it was
asked for. An action that freezes its record doesn't wait, since it takes its number as it runs.

**Finalizing.** A quote, an invoice or a contract is drafted, then finalized: it takes a number, is frozen, and its
document is made and kept with it. One action does that, with these clauses:

```yaml
actions:
  finalize:
    meaning: "Finalize the invoice: it takes the next number, is frozen with its lines, and its PDF is made."
    ...
    freeze:
      parts: [lines]                                    # frozen with it
      corrections: [record_payment, issue_credit_note]  # what may still run on it
    sequence: { property: number, pattern: "RE-{YYYY}-{0000}" }
    render:
      template: invoice.html                            # in the pack's templates/ folder
      include: [client, corrects, corrects.lines]       # what else the template reads
      einvoice: { profile: facturx-en16931, template: factur-x.xml }
      file_name: "invoice.pdf"                          # optional
    archive_to: blob_store
```

- **`freeze`** is `true`, or names `parts`, links to many whose records are frozen with it, and `corrections`, the
  other actions of the type that may still run on it. Freezing keeps the SHA-256 of what the record and its parts
  hold. After that, nothing runs on its parts, and only its corrections run on it. A type has at most one action
  that freezes it.
- **`sequence`** writes the next number of a run without gaps into a string `property` as the record is frozen.
  `{YYYY}`, `{YY}` and `{MM}` are the year and month it's given in, and `{0000}` is the counter, as wide as it has
  zeros, up to twelve. The counter starts again whenever what's around it changes, so `RE-{YYYY}-{0000}` starts at
  1 each year. A number is at most 60 characters, without a slash or a control character.
- **`render`** makes the record's document from a template as it's frozen. `include` names the links the template
  reads besides the record and its parts, or a link of one, such as `corrects.lines`, whose first link is read too.
  An `einvoice` is embedded in the PDF: `facturx-en16931` is Factur-X (ZUGFeRD) at the EN 16931 profile. A
  template's name is lower-case letters, digits, dashes and underscores, ending `.html`, `.xml`, `.csv` or `.txt`.
- **`archive_to`** files the rendered document in a capability that holds files, such as `blob_store` (section 14),
  which the file asks for. When it's an `optional_capability` that isn't connected, nothing is filed.

`sequence` and `render` come only with `freeze`, and `archive_to` only with `render`.

**Pages for people outside.** `public` lets a person without an account run the action from a page Sepia serves,
which is an engine's affair. There are two kinds:

```yaml
actions:
  mark_signed:
    ...
    public:
      kind: sign
      name: signing
      label: "Send for signing"
      signer: { name: client.name, email: client.email }   # who it's sent to, read from the record
      shows: [name, number, starts_on, ends_on, total]     # what the page shows, as it was frozen
      template: signature.html                             # the protocol page added to the signed document
  request_quote:
    target: none
    ...
    public:
      kind: request
      name: quote
      label: "Ask for a quote"
      summary: "Tell us what you need."
      fields:
        - { param: name, label: "Your name" }
        - { param: email, label: "Email" }
      set: { source: website }
```

- **`sign`** sends a link to one frozen record's page. Its type has an action that freezes it, and the action works
  on the record and needs no parameters, since the signer gives none. `signer` says where on the record, or a `one`
  link away, the signer's `email` is, and their `name`. `shows` names the record's own properties and record
  functions, and `template` the protocol page added to the signed document.
- **`request`** is a form anyone may fill in, on an action with `target: none`. `fields` are 1 to 12 of its
  parameters, none a record, since a person outside can read none, and `set` gives the rest as plain values, such
  as `website` or `3`. Every required parameter is a field or set.

`name` is snake_case and names one page in the file. The page runs the action as an actor cleared for exactly what
that page shows, so `allowed_if`, `run` and `eyes` apply as they do to anyone.

## 9. Security

Every object type has a `security` section.

```yaml
security:
  read: { level: internal, compartments: [procurement] }
  properties:
    freight_cost: { level: confidential, compartments: [finance] }
  raise:
    - when: "is_defence"
      to: restricted
    - from: order
  actions:
    expedite:
      run: { level: internal }
      eyes: { internal: 2, confidential: 0 }
  releases:
    - { to: carrier, fields: [tracking_number, params.budget] }
```

| Key | Required | What it is |
|---|---|---|
| `read` | yes | What an actor needs to see records of this type |
| `properties`, `links`, `functions`, `rules` | no | Higher requirements for single parts |
| `raise` | no | What makes single records more sensitive |
| `actions` | if there are actions | An entry for every action |
| `releases` | no | Data that may deliberately move to a lower level |

**Clearance.** Actors are people, agents and services. Each has one level and some compartments, set
on its account rather than here. An actor passes a requirement when its level is high enough and it
holds every required compartment. Rules treat all actors alike: an agent and a person with the same
clearance get the same answer.

**Inheritance.** Everything inherits `read`. A part can raise the level, and its compartments add to
the ones it inherits, so a part can never be easier to read than its type. In the example,
`freight_cost` needs `confidential`, `procurement` and `finance`. A function's or rule's requirement
is the highest level and all the compartments of what it reads, which the compiler works out, joined with
its entry under `functions` or `rules`, if it has one. A rule's entry keeps it from anyone cleared for less,
such as a rule whose condition names a record that's itself more sensitive than what the rule reads. Reading a
link counts as reading the type at its far end, so `count(orders)` needs what `Order` needs, and an
inverse carries any requirement on its link. `source_missing` needs what its record's type needs too.

**Raise.** A record can become more sensitive in two ways:

- **`when` and `to`:** a condition raises the record to a level. The condition may only name properties
  on the same record, not links or functions that follow links.
- **`from`:** the record follows a `one` link, and is never less protected than the linked record's raised
  level. A shipment with `from: order` becomes `restricted` when its order does. An empty link adds
  nothing. Secrecy only spreads where a type declares it, so a secret order doesn't make its supplier
  secret.

A record's effective level is worked out when it's written and stored with it, so reads only compare
values. When a record's level changes, the records that follow it are updated too.

**Chains.** A record an actor can't read ends a chain for that actor. `reachable` gives them neither that
record nor anything reached only through it, so a hidden record in the middle never connects two they can
read. Reading `reachable(step, n)` needs what reading `step` needs.

**Actions.** `run` is what an actor needs for the action to exist for it at all. It inherits `read`,
and can only add to it. `eyes` is how many eyes the action needs:

| `eyes` | Means |
|---|---|
| `0` | Runs at once |
| `2` | One person approves |
| `4` | Two people approve |

`eyes` is one number, or a map from level to number. With a map, the actor uses the entry for the highest
level at or below its own, and the map needs an entry for the `run` level.

`eyes` can also depend on the values, as a list of cases. Each case has `eyes`, a number or a map by level,
and every case but the last has a `when`, CEL on the record and `params`, the same as `allowed_if`. The first
case whose `when` holds applies, and the last has no `when`, so it covers everything else. A `null` `when` doesn't
hold. The engine works the cases out on the full data when the action is proposed and again when it's approved,
and an approval never needs fewer eyes than the proposal did. Until its values are known, an action shows the
most any case asks for.

```yaml
      actions:
        draft_order:
          run: { level: internal }
          eyes:
            - when: "params.quantity * params.option.price <= money(2000, 'USD')"
              eyes: 0
            - eyes: 2
```

An actor only learns how many eyes came back, the same as with `allowed_if`, so a case that reads what `run`
can't read gets a warning. Only people count as eyes. An
approver needs the same clearance as `run`, and can't be the actor or the person the actor works for.
Whoever proposes an action can withdraw it until it's decided. A proposal ends approved, declined or
withdrawn. An agent's run names who asked for it, if anyone, and that person can't approve it either.

**Writing down.** Data can't move somewhere less protected by accident. Setting a property, or sending a
value to an external system, from something with a higher level or more compartments is a compile
error unless `releases` names it. Filling in an `undo`'s parameter counts too, because whoever can run the
undo can read its parameters. In `releases`, `to` is a system, a property of this type, a property of another type
written `Type.property`, such as on a record an action creates, or an undo's parameter written `action.param`, and `fields` lists properties, parameters, functions and link paths, spelled as `with`,
`set` or `undo` uses them. An external system's level comes from its profile. A parameter's requirement defaults
to the action's `run`. At runtime, a record whose `raise` condition has fired is refused, even if the field is
released, and that includes a record given as a parameter.

**What the engine does with this:**

- A property, or the result of a function, that the actor can't read comes back as `withheld`, never
  null. Null means no value, so an agent could decide wrongly. That includes a function that follows a
  link into a record the actor can't read.
- A record the actor can't read doesn't come back at all.
- A flag is seen only by actors who pass its rule's requirement, which covers everything the rule reads.
- An actor can't filter, sort or group by what it can't read, because that would reveal it.
- An action the actor can't run doesn't appear.
- `allowed_if` is worked out on the full data, and the actor only learns whether it passed.
- Results are filtered by security before they are ranked.
- An agent's clearance is capped by what its model endpoint may receive.
- Model search only returns what the actor could read.
- Every read and action is logged against the account. The language has no setting for this.

**Untrusted text.** Every value from a source reaches agents as data, never as instructions. `text`
values and document text are also marked as untrusted. Injected text can't grant permissions, because
the security guard runs outside the model, but it could steer an agent within its rights. So risky
actions should keep their eyes.

## 10. Interfaces

An interface is a shape that several object types implement, so one query can cover all of them. It
holds no data, and each result still passes its own type's security.

```yaml
interfaces:
  PersonRelated:
    meaning: "Holds data about an identifiable person."
    properties:
      person_name: { type: string, meaning: "The person's full name." }

object_types:
  Contact:
    implements:
      - { interface: PersonRelated, map: { person_name: full_name } }
```

An interface can declare `properties`, `links`, `functions` and `actions`, without bodies. An
implementing type must have each member with the same name and a compatible type, or name its own
member in `map`. A type can implement several interfaces.

`PersonRelated` is the convention for personal data: declaring it makes "everything about this
person" one query, and deletion will build on it later. It doesn't catch names inside free text or
documents. A type with data about identifiable people should implement it.

**Standard interfaces (`0.2`).** Every `0.2` file has these without declaring them, so a view, a connector or a pack
can rely on their shape whatever business it's for. Their names are the language's, so a `0.2` file can't declare a
type or an interface with one.

| Interface | Has | What relies on it |
|---|---|---|
| `Threadable` | `subject`, `correspondent` (strings), `state` (an enum with at least `waiting_on_us`, `waiting_on_them` and `closed`), `first_message_at`, `last_message_at` (timestamps), `message_count` (integer) and `last_message_id` (string) | A mailbox files its messages into these, one record per thread, and a reply answers the latest message by its id |
| `FileContainer` | `path` and `name` (strings), and `parent`, a `one` link to a `FileContainer` | A file store's folders |
| `FileItem` | `path`, `name` and `kind` (strings, `kind` a media type), `size` (integer, in bytes), `modified` (timestamp), and `folder`, a `one` link to a `FileContainer` | A file store's files |
| `Schedulable` | `starts_at` and `ends_at` (timestamps) | Calendars |
| `BackupSnapshot` | `taken_at` and `checked_at` (timestamps), `destination` (string), `size` (integer, in bytes), `state` (an enum with at least `running`, `done` and `failed`) and `restore_ok` (boolean) | Backups, and the checks that restoring them works |

They're written in the language itself, in the compiler's `standard.yaml`, which also says what each member means.
A type names its own members with `map`, as for any interface: `implements: [{ interface: FileItem, map: { kind:
media_type } }]`.

In a `0.2` file, two more things hold for every interface: an implementing enum has every value its interface's
enum lists, because something relying on the interface sets them, and an implementing link has the interface link's
cardinality and goes to the type it names, or, when it names an interface, to a type that implements it.

## 11. Documents

`Document` is a built-in object type for PDFs, emails and contracts. Its properties are fixed: `title`,
`kind`, `source`, `captured_at` and `text`. Its text is untrusted and always searched semantically,
chunk by chunk. Object types link to it like any other type.

```yaml
documents:
  kinds:
    supplier_contract:
      meaning: "A signed agreement with a supplier, including prices and delivery terms."
      read: { level: confidential, compartments: [procurement] }
```

A document is read at the level of what it's filed on. Its kind, from its file's name or a person, can raise that
and never lowers it, and a document of an unknown kind keeps the level it has. Facts that AI extracts from a
document are proposals, not data.

## 12. Tests

Tests check that the model carries its meaning. They sit on the object type they mostly concern.

```yaml
tests:
  - question: "What's our spend with Bosch last quarter?"
    uses: [total_spend, supplier, placed_on]
```

Each test is a question and the parts of the model the copilot should use to answer it. `uses` names
any property, link, inverse, function, rule or action, on this type or as `Type.name`. The compiler
checks the names exist. A new version can't go live if the copilot picks the wrong parts.

## 13. Bindings

Bindings say where the data comes from. They live in their own file, `bindings.yaml`, so replacing an
ERP doesn't change the ontology.

```yaml
language: "0.1"
sources:
  erp: { connector: postgres, timezone: UTC }
bindings:
  - object_type: Supplier
    from: erp.Purchasing.Vendor
    source_key: BusinessEntityID
    priority: 1
    columns:
      name: Name
      account_number: AccountNumber
      active: ActiveFlag
  - object_type: PurchaseOrder
    from: erp.Purchasing.PurchaseOrderHeader
    source_key: PurchaseOrderID
    columns:
      order_number: { sql: "CAST(PurchaseOrderID AS VARCHAR)" }
      placed_on: OrderDate
      status:
        from: Status
        map: { 1: pending, 2: approved, 3: rejected, 4: complete }
      net_total: { from: SubTotal, currency: USD }
    links:
      supplier: { column: VendorID }
  - object_type: OrderLine
    source: erp
    query: |
      SELECT d.*, h.VendorID
      FROM Purchasing.PurchaseOrderDetail d
      JOIN Purchasing.PurchaseOrderHeader h USING (PurchaseOrderID)
    source_key: PurchaseOrderDetailID
    columns:
      quantity: OrderQty
    links:
      order: { column: PurchaseOrderID }
```

| Key | Required | What it is |
|---|---|---|
| `object_type` | yes | The type this fills |
| `from` | one of these | `source.schema.table`, or the connector's entity name |
| `source` and `query` | one of these | A source, and a DuckDB `SELECT` across its tables, for joins and sums |
| `sources` and `query` | one of these | Two or more sources, and a DuckDB `SELECT` that joins their tables, for a record whose values come from several sources at once |
| `source_key` | yes | The column, or a list of columns, that identifies a source record |
| `row_keys` | no | With `sources`: each source to the query's column holding that source's own key for the row |
| `where` | no | A DuckDB SQL condition, with `from` |
| `priority` | no | Which binding wins when several fill a property; lowest number wins; default `1` |
| `authority` | no | `source` (default) or `sepia`: who owns these values |
| `mode` | no | `copied` (default); `live` isn't in this version |
| `incremental` | no | With `from`: `{ column, full_every }`. Each sync reads only rows whose `column` is past the last one read, such as an `updated_at`, and every `full_every` syncs (default 24) it reads the whole table, so rows that went away are noticed |
| `columns` | yes | Property name to source column, or a map with the options below |
| `links` | no | Link name to `{ column }`, or `{ columns: [...] }` for a composite key, or `{ column, on }` (or `{ sql, on }`) to match a property of the target from any source |

**Source options:** `connector` is a name from the connector catalog. `timezone` is the zone of
timestamps that have none, default UTC. `security: { level }` is the source's floor (`0.2`). Table and column names
are spelled as the source reports them.

**A source's floor (`0.2`).** Some sources hold nothing that may be kept below a level, such as a payroll system.
`security: { level: confidential }` on the source says so, and a binding then fills no property or link that reading
needs less than that level: each one needs the floor of every source its binding reads, by its type's `read` or its
own requirement, or the compiler refuses it. Anything else that fills types from a source, such as a step that
transforms its tables first, keeps the same floor.

```yaml
sources:
  payroll: { connector: postgres, security: { level: confidential } }
```

**Column options:** `from` (a column), `sql` (a DuckDB SQL expression on one row, instead of `from`), `map`
(source values to enum values), `currency` (for `money`, the same on every row) or `currency_from` (for
`money`, the column holding each row's currency), `priority` and `authority` (for this property only), and
`source` (with `sources`: which of them the value comes from).

**Several sources in one binding.** With `sources`, the query joins tables from each, named with their source
first, as `billing.v1.customers`:

```yaml
  - object_type: Account
    sources: [crm, billing]
    query: |
      SELECT a.AccountNumber, a.Id AS account_id, c.id AS customer_id, a.Name, c.balance, c.currency
      FROM crm.sobjects.Account a
      JOIN billing.v1.customers c ON json_extract_string(c.metadata, '$.account_number') = a.AccountNumber
    source_key: AccountNumber
    row_keys: { crm: account_id, billing: customer_id }
    columns:
      account_number: { from: AccountNumber, source: crm }
      name: { from: Name, source: crm }
      balance: { sql: "src.balance / 100.0", currency_from: currency, source: billing }
```

- `source_key` names the record across all of them, such as a number both hold. A record's ID starts with the
  sources' names joined by `+`, as `crm+billing:`, so a source's name can't hold `+` or `:`.
- A column with `source` says which source its value came from, and `row_keys` which row of that source, so each value
  can say both. A column without `source`, such as one worked out from both, came from the joined row.
- If one of its sources isn't read in a sync, because it's skipped or not due, the binding doesn't run. Its records
  keep their last values and aren't marked missing.
- It can't be `incremental`, and every table it reads is read whole: a join over part of a table would build records
  from part of their rows. A table bound `incremental` elsewhere is read whole when a query also reads it.
- Its rows hold no one source's keys, so a link from it is matched `on` a property, and so is a link to a type bound
  only this way.

**Several bindings for one type.** Without `identity`, each source row is its own record, unless two
bindings read the same source with the same key. When rows merge, each property takes the first non-null
value in priority order. A tie goes to the binding listed first, and the compiler warns about it. A `one`
link is chosen the same way, and a `many` link keeps every target. Required properties and invariants are
checked on the merged record. If one source's row goes away, the record keeps that source's values until
another source fills them, and `source_missing` only becomes true once all its rows have gone.

**Links.** The column holds the `source_key` of the target's binding from the same source, so the target
needs a binding from that source, with `columns` in the same order as that `source_key`. A link can be bound once, by either end's name, in whichever
binding has the column. If no such record exists, the link stays empty and the row is reported to the
data manager. A `null` column simply means no link. A `required` link that ends up empty sends the row to
quarantine. So don't use `where` to drop parent rows that others link to, such as inactive suppliers. Bind
a property for that instead.

**Links on a property.** With `on`, the link goes to the record whose property `on` holds the column's value,
whichever source that record came from:

```yaml
  - object_type: Booking
    from: chartering.public.bookings
    source_key: booking_no
    columns: { ... }
    links:
      vessel: { column: imo, on: imo_number }          # the vessel with this IMO, from any source
  - object_type: ListEntry
    from: lists.public.targets
    source_key: id
    columns: { ... }
    links:
      company: { sql: "string_split(identifiers, ';')", on: registration_number }
```

- The value is cast to the property's type and compared exactly. Similar values never match, and an empty value
  matches nothing.
- `sql` is a DuckDB expression on one row, in place of `column`. If it gives a list, the link goes to the record
  holding any of its values.
- Only a `one` link, bound by its own name, can be matched `on` a property, and the property can't be money.
- Reading the link, from either end, needs what reading that property needs: knowing which record a value matched
  tells the reader the record's value.
- When records of the target merge, rows that became one record count as one match.
- If the values match two or more different records, the link stays empty, because guessing could link the wrong
  record. The sync reports how many were left empty this way.
- When the target's source isn't read in a sync (it's skipped or not due), the link matches the target's records
  as the store last had them.

**Casting.** Values are cast to the property's type where that's safe: any number to `decimal`, a whole
number to `integer`, a timestamp to `date` by its UTC date, and any scalar to `string`.

**Who owns what.** A property with no binding is owned by Sepia. A property with `authority: source` is
overwritten by each sync, so only a `call` to that source can really change it. Every value remembers
the source record it came from. Raw source records are kept unchanged, so a wrong merge can be undone once
that's designed.

**Quarantine.** A source row that doesn't fit its property, or breaks an invariant, goes to quarantine
and changes nothing. An existing record keeps its last good values, and a flag on it says that newer
data is waiting. A new record isn't created until the row is fixed.

**Rows that disappear.** When a source row is deleted, or stops matching `where` or `query`, the record stays and its
built-in `source_missing` becomes `true`, and the data manager is told. A record isn't deleted because a
source row went away. Rules that shouldn't fire on such records test `source_missing != true`.

## 14. External systems

A `call` names `system.operation`, and the operation comes from that system's connector profile, in
`connectors/<system>.yaml` beside the ontology. To write back to a source, use the source's name as the
system: `call: erp.update_order` reads `connectors/erp.yaml`. The catalog ships prepared profiles. If a
system isn't in the catalog, the modelling agent drafts one, and a person reviews its write operations
before they go live.

The language needs these things from a profile: the system's security `level`, and each operation's
parameters, what it returns, and whether it can be safely repeated.

```yaml
connector: carrier
type: rest
security: { level: public }
operations:
  expedite:
    params:
      tracking_number: { type: string }
      budget: { type: money }
    returns:
      new_eta: { type: date }
    idempotent: true
```

| Key | What it is |
|---|---|
| `connector` | The profile's name |
| `type` | The connector type, such as `sql`, `rest`, `odata`, `files`, `streams` or `sparql` |
| `security` | The system's `level` |
| `meets` | The capabilities the system meets, such as `[mailbox]`, below |
| `operations` | What can be called, each with the keys below |
| `params` | Each with a property `type`, and `required` (default `true`) |
| `returns` | Optional values the call hands back, readable as `result.x` in `on_done` |
| `idempotent` | With `true`, the outbox worker retries a connection error with the same idempotency key, and only reports `unknown` when it gives up. With `false`, any connection error is `unknown` |

The rest of a profile, such as login and sync details, belongs to the connector and isn't part of this
language. It goes in a section named after the profile's `type`, at the top and in each operation, such as `rest:`
for a REST system or `mail:` for a mail system, whose operation says the message it sends. The compiler leaves that
section alone, and refuses any other key. `rest` is always allowed. A profile, and each operation in it, may hold a `rest` section for the connector's own details,
such as where an operation is sent, and the compiler leaves it alone.

**Capabilities.** A file asks for what it needs as a capability, such as `mailbox` or `blob_store`, never as a
vendor, so the same pack works on Gmail, Microsoft 365 or a mail server the firm runs. A capability is a named
contract: what it's for, the standard interfaces the types it fills implement, and the operations every system
meeting it offers, written as a profile's are.

```yaml
needs_capability: [mailbox]           # nothing works without one
optional_capability: [blob_store]     # used when there's one
capabilities:
  crm:
    meaning: "Where the firm keeps its clients and contacts."
    fills: [PersonRelated]
    operations:
      add_contact:
        params:
          email: { type: string }
          name: { type: string, required: false }
        returns:
          id: { type: string }
```

The standard capabilities are `mailbox` (fills `Threadable`; `compose` and `reply`), `blob_store` (fills `FileItem`
and `FileContainer`; `upload`, `move`, `rename` and `delete`), `calendar_store` (fills `Schedulable`) and
`backup_store` (fills `BackupSnapshot`), with their operations in the compiler's `standard.yaml`. Anyone can add one
under `capabilities`, with a snake_case name that isn't a standard one's. Each may be given as one name or a list,
and none is both needed and optional.

A profile that says `meets: [mailbox]` offers every operation of the contract: each of its parameters, of the same
type, optional where the contract's is, no other required parameter, and everything it returns, of the same type. A
profile may take more optional parameters, and offer more operations, than the contract has.

## 15. What makes an ontology valid

A valid ontology keeps these rules beyond its shape. The compiler fails on a broken one and names the
place and the fix. A warning doesn't stop it compiling.

**Names and references**

1. Names are unique within their section, types and interfaces share one set of names, and a type's
   members share one set of names.
2. `title`, `identity` and `map` name members of the type. `identity` names properties, and `title` and
   `key_properties` name properties or record functions. `shows_first` names parts a record has, other than
   identity, and record functions of the type, each once. `icon` is one word of lowercase letters, digits and
   underscores. `when` names one or two different properties or record functions of the type, each a `date` or a
   `timestamp`.
3. A link's `to`, a binding's `object_type` and a test's `uses` name things that exist.
4. An `inverse` doesn't clash with a member of the other type.
5. `suggests` and `undo` name actions of the same type.
6. Security requirements name levels and compartments that exist.
7. An implementing type has every member of its interfaces, with compatible types.

**Meaning**

8. Every object type, property, link, function, rule, action, parameter, interface and document kind
   has a `meaning`. Every action has a `use_when`.
9. One alias can't point at two things of the same kind on a type, and one alias can't point at two
   metrics or two object types anywhere.

**Logic**

10. Every expression parses and type-checks against the ontology.
11. A function returns the type it declares, and a set function uses `records`.
12. A `must`, `when`, `allowed_if` or `raise` condition is boolean, and a flag's `value` is a number.
13. Function references form no cycle.
14. `params.x` appears only in the action that declares `x`, and `previous` only in an `undo`.

**Actions**

15. Every effect's target exists, and its value fits the target's type. `null` only clears a property
    that isn't required.
16. An action has at most one `call`, and with a call, `effects` holds nothing else.
17. `on_done` appears only with a call, and holds no call.
18. A `call` matches an operation in the system's profile, with every required parameter and no others.
19. An action with `target: none` creates a record, and sets every required property and link of it.
20. Every `context` path resolves.

**Security**

21. Every action has an entry in `security.actions`, with `run` and `eyes`.
22. `run` only adds to `read`, and `eyes` is 0, 2 or 4, with an entry for the `run` level. In a list of cases,
    every case but the last has a `when` that's true or false, and the last has none.
23. A part's requirement only adds to `read`.
24. A `raise` condition names only properties on the same record, and raises above `read`. A `from` names
    a `one` link, and `from` links form no cycle.
25. Moving data somewhere less protected is released, or it's an error.

**Bindings**

26. A binding's `query`, `where` and `sql` are one statement each, so none holds a `;` outside quotes.
27. A link bound with `on` is a `one` link bound by its own name, `on` names a property of its target that isn't
    money, and the binding gives one `column` or `sql`, not both. A link without `on` gives `column` or `columns`.

**What `0.2` adds**

28. `language` is `"0.1"` or `"0.2"`, and only a `0.2` file uses what `0.2` adds: the clauses and the effect in
    section 8, the standard interfaces, a source's `security`, and the keys of section 14 at the top of the file.
29. `delay_seconds` is a whole number from 10 to 86400, and an action that freezes has none.
30. A type has at most one action that freezes it. `freeze` names links to many of the type as `parts`, and other
    actions of the type as `corrections`.
31. `sequence` and `render` come with `freeze`, and `archive_to` with `render`. A sequence's `property` is a string
    property of the type, and its `pattern` fills in only `{YYYY}`, `{YY}` and `{MM}`, has one counter, and makes
    numbers of at most 60 characters with no slash.
32. Templates are named as section 8 says. `include` names links of the type, or a link of one whose first link is
    included or a part. An `einvoice` is `facturx-en16931`, and a `file_name` holds no slash.
33. `archive_to` names a capability the file needs or may use, which fills `FileItem`.
34. `delete` gives one record, not a list or a document. An action that freezes deletes nothing, and a correction
    doesn't delete its frozen record.
35. A `public` page is `sign` or `request`, with a snake_case `name` no other page has and a `label`. A `sign` page's
    type is frozen by an action, its action works on the record and needs no parameters, its `signer` has an `email`
    and both name values of the record or a `one` link away, it `shows` the record's own values, and it names a
    `template`. A `request` page's action has `target: none`, its 1 to 12 `fields` are parameters that aren't
    records, `set` gives other parameters plain values of their type, and every required parameter is one or the
    other. Neither has the other's keys.
36. A standard interface's name is the language's. An implementing enum has its interface's values, and an
    implementing link its interface link's cardinality and target.
37. A capability a file declares has a snake_case name that isn't a standard one's, `fills` names interfaces, and its
    operations' parameters are property types. `needs_capability` and `optional_capability` name capabilities, none
    in both. A profile `meets` capabilities that exist, and offers each one's contract.
38. A source's floor names a level, and a binding fills nothing whose reading needs less than the floor of the
    sources it reads.

**Warnings**

- A `context` path needs more clearance than `run`, so some actors will see it as `withheld`.
- An action sets a property with `authority: source`, and the next sync will overwrite it.
- A `text` property is used in an expression, which lets untrusted text affect logic.
- A required property has no binding and no action that sets it.
- A link is matched `on` a property that no binding of its target fills, so it never finds a record.
- An object type has no binding and no action that creates it.
- An `allowed_if` reads something the `run` clearance can't, so an actor could probe it by trying values.
- An action deletes a record a source fills, which the next sync brings back.

## 16. Not in this version

- Undoing a merge.
- An action with several external calls.
- `mode: live` bindings.
- Currency conversion.
- Functions with arguments.
- Approval deadlines.
- A flag whose severity depends on its data. A rule's severity is fixed.
- Following a hierarchy of unbounded depth. `reachable` follows a chain of one type at most 10 steps, and a
  function otherwise follows as many levels as it names.
- Agent limits, which are an engine feature rather than language.
- Calling a capability rather than a system. A `call` names a system whose profile meets it.
- Custom connector logic.
- Places as areas or lines, distances between places, and comparing them. A place is a point.
- Matching a `many` link, or a link bound by its inverse's name, `on` a property. Bind it from the other end.
- A type made from several sources joined together. Each binding reads one source, and records from several
  sources become one through `identity`.
