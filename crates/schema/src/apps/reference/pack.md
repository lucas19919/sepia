# Writing a pack

A pack is an app as files: the types it adds, what's worked out about them, what people may do, and its screens. There
is no code in it. `example` beside this is a whole pack that works: start from it.

## The order to work in

1. Read the model with `orient` and `search_model`, so the app builds on the types that are there.
2. Write the files and call `save_pack`. It checks everything as installing would, and says what to write instead.
3. Call `test_pack`. It works out every formula, rule and screen on real records in a throwaway copy, and warns about
   what's slow, empty, or reads a column that isn't there. Fix it, save and test again.
4. Call `install_pack`. It drafts a change. A person reviews and publishes it; you can't.

To change an installed app, raise `version`, save, test, and call `install_pack` again. What people changed stays.

## The files

| File | Holds |
|---|---|
| `ontology.yaml` | `language: "0.2"` and `object_types`: the types the app adds. Required |
| `app.yaml` | The app's name, icon and tabs. Required |
| `bindings.yaml` | Where a source fills its types. Without it, Sepia keeps their records and only actions change them |
| `transforms.yaml` | Steps that clean a source's tables first |
| `connectors/<system>.yaml` | What a system offers, never its address or login |
| `templates/<file>` | Documents an action makes |

For the language of `ontology.yaml`, call this tool with `section`. The ones you need most are `Object types`,
`Links`, `The logic language`, `Functions`, `Rules`, `Actions`, `Security` and `Bindings`.

## Building on the model's types

Link to a type the model has by its name. The other side gets the `inverse`, which formulas can follow back.

```yaml
links:
  supplier: { to: Supplier, cardinality: one, inverse: ranking, meaning: "The supplier this is about." }
functions:
  open_orders:
    returns: integer
    meaning: "How many orders this supplier still has open."
    expression: "size(supplier.orders.filter(o, o.is_open))"
```

You can't add a property to a type the model has. Add a type of your own that links to it.

## Records from a source

`bindings.yaml` holds `bindings`, a list. Each fills one of the pack's own types from a table of a source that's
connected, named `source.schema.table`. `build_status` lists the sources. A link's column holds the other record's key in
the same source.

```yaml
bindings:
  - object_type: SupplierRank
    from: erp.Purchasing.Vendor
    source_key: BusinessEntityID
    columns:
      name: Name
    links:
      supplier: { column: BusinessEntityID }
```

An app that needs a mailbox or somewhere to keep files says `needs_capability` or `optional_capability` at the top of
`ontology.yaml`. `list_connectors` names them, and `capabilities` adds one the standard list lacks.

## app.yaml

At its top: `name`, `icon` (one plain word), `version`, `summary` (at most eight words), `needs` (apps it builds on),
`joins`, `entries`, `agents`, `exports` and `inline_parts`.

Every entry has a `name`, a `label` and a `view`:

| `view` | What it needs | What else it may have |
|---|---|---|
| `table` | `type` | `columns`, `filters`, `sort`, `actions`, `quick_edit`, `queue_mode` |
| `board` | `type`, `group_by` (an enum) | `move_action`, `columns`, `filters`, `sort`, `actions`, `quick_edit`, `queue_mode`, `late`, `open`, `since`, `owner`, `sum` |
| `calendar` | `type`, `date` | `columns`, `filters`, `actions`, `late`, `open`, `hours` |
| `thread` | `type` | `columns`, `filters`, `sort`, `actions` |
| `files` | `of`: the types whose documents it lists | |
| `overview` | `widgets` | `period`, `quick_actions` |
| `backups` | | |

- `columns` and `filters` are lists of a type's properties, links and functions, or paths such as `supplier.name`.
- `sort` is `{ by: score, descending: true }` on an entry. On a widget it's two keys: `sort: score` and
  `descending: true`.
- `quick_actions` are written `Type.action`; `actions` are the type's own, by name.
- `period` is `6m`, `12m` or `24m`.
- `queue_mode` is `true`, or a map of `label`, `call` and `log`.

An overview's `widgets` each have a `kind` and a `label`, and may have a `width` of 3, 4, 6 or 12 twelfths, and a
`filter`:

| `kind` | What it needs | What else it may have |
|---|---|---|
| `number` | `measure` | `dated_by` |
| `bars` | `measure`, `by` | `compare`, `dated_by` |
| `line` | `measure`, `dated_by` | `compare` |
| `table` | `measure`, `by` | `dated_by` |
| `records` | `type` | `columns`, `sort`, `descending`, `limit` (up to 20) |
| `flags` | `type` | `rule`, `limit` |
| `decisions` | | `limit` |
| `heading` | | |

A `measure` is a function with `over: set`, written `Type.function`, or `Type.count`.

`agents` suggests agents to set up with the app: each an `id`, a `task` in plain words, a `level`, and `handles`, the
rules whose flags it works on, written `Type.rule`.

## What often goes wrong

- **Words in expressions are quoted twice.** `set: { state: "'planned'" }`, because every value is an expression.
- **A sum of money over nothing is `null`**, not 0, and so is anything worked out from it. Name the sum as a function,
  then say `spend == null ? money(0, 'USD') : spend` in the one that uses it.
- **Comparing with `null` gives `null`**, which counts as no in a rule or a filter. Test `x != null` first.
- **Following a list of links repeats records.** Use `distinct(...)` before counting them.
- **A formula that follows many links is worked out for each record shown.** Name what's used twice as a function of its
  own, filter early, and keep the heavy ones off tables, sorts and filters. `test_pack` times each.
- **Give a flag a way to close.** Say in its `meaning` what closes it, and in `suggests` which action does.
