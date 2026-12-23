# Guesses

## Language guesses

1. **Needs a spec change. What `context` shows for a function that returns records.** Section 6 says a
   `context` can name such a function, and section 8 lists "properties, functions and link paths". Neither
   says which fields of each returned record the agent sees, or whether a path can continue through the
   result, as in `work_orders_at_risk.start_date`. An agent needs a work order's start date and quantity to
   decide, so this changes what gets written. I named the function alone, assumed each record shows its
   `title` and `key_properties`, chose `WorkOrder.key_properties` on that basis, and added `needed_by` so
   the most important date is also a plain value. Another writer could reasonably write the longer path or
   more helper functions.

2. **Minor. Whether following a link through a list keeps duplicates.** Section 5 says it "flattens" and
   doesn't say more, and there is no `distinct`. `work_orders_at_risk` goes from a part through BOM lines to
   assemblies to work orders, so two current BOM rows for the same pair could list a work order twice. I
   assumed duplicates are kept. No number here depends on it, because `needed_before_arrival` adds up per
   BOM line on purpose, and I avoided counting through a flattened list.

3. **Minor. Whether an empty foreign key counts as "no such record".** Section 13 says a link with no
   matching record stays empty and the row is reported to the data manager. It doesn't say whether a null
   column is reported too. `BillOfMaterials.ProductAssemblyID` is nullable, so I dropped those rows with
   `where` and made `assembly` required. Nothing links to them, so section 13's warning about `where`
   doesn't apply.

4. **Minor. Null arguments to Sepia's own functions.** Section 5 spells out null handling for `min` and
   `max`, but not for `add_days` or `days_between`. I relied on "calculating with `null` gives `null`" for
   `add_days(order.placed_on, supply_option.average_lead_time_days)` when a line has no supply terms.

5. **Minor. A `with` value that works out to null.** Section 8 covers null in `set` but not in `with`. For
   the optional `needed_by` parameter of `request_expedite`, I assumed null means the parameter is left out.
   The spec also doesn't say what happens if a required parameter's value is null at runtime. All my required
   parameters come from required properties or from `remaining_qty`, which can't be null when `allowed_if`
   passes.

6. **Minor. Whether a query binding's vanished row counts as "disappeared".** Section 13 covers a source row
   that is deleted or stops matching `where`. It doesn't mention a row dropping out of a `query`, such as
   when a join partner goes away. I assumed the same result, `source_missing: true`, and `OrderLine.is_open`
   relies on it, because `OrderLine` is bound by a `query`.

7. **Minor. Whether `on_done` is mandatory with a call.** Section 8's Required column says "with a call",
   which reads as required, and rule 17 says it "appears only with a call", which reads as merely allowed.
   Both my calls have an `on_done`, so nothing here depends on the answer.

8. **Minor. The top level of a connector profile.** Section 14's table covers only `params`, `returns` and
   `idempotent`. `connector`, `type`, `security` and `operations` appear only in the example, and `rest` is
   the only `type` value shown. I copied the example's shape.

9. **Minor, and not a guess: section 16 limits part of the goal.** The schema's BOM has several levels
   (`BOMLevel`), and a function can only follow as many as it names. I follow one level: a component to the
   assembly it directly goes into, to that assembly's work orders. A delay deeper down shows only once a work
   order is open for the intermediate assembly, so warnings about finished goods come later than they could.
   Naming more levels was possible, but it would make the shortfall logic much longer. Section 16 excludes
   this deliberately, so I'm not asking for a change.

## Business guesses

### What I assumed about the data

- `Status` means 1 pending, 2 approved, 3 rejected, 4 complete. The schema doesn't say, so I took this from
  the spec's example. A pending order counts as open, so its goods count as coming.
- `WorkOrder.EndDate` is empty until production has finished. If it holds a planned end date, `is_open` is
  wrong and work orders drop out of the risk logic.
- `WorkOrder.StartDate` is the day the components are needed, and each work order needs its whole
  `OrderQty × PerAssemblyQty`.
- `ReceivedQty` includes rejected goods, and the supplier still owes what was rejected.
- `AverageLeadTime` is in days and counts from the order date.
- `PurchaseOrderHeader.ShipDate` is planned or actual, and goods can't arrive before it. It can push the
  expected arrival later but never earlier.
- All stock in `ProductInventory` is usable by production, in every location, with nothing reserved.
- Rows with an empty `ProductAssemblyID` mark a top-level product and aren't real components.
- All money is in USD, because the schema has no currency column.
- Timestamps are in UTC, because the schema's `TIMESTAMP` columns carry no zone.
- Keys and joins that the schema doesn't declare: `ProductID` + `BusinessEntityID` identifies a
  `ProductVendor` row; `BusinessEntityID` + `PersonID` + `ContactTypeID` identifies a `BusinessEntityContact`
  row; `PersonID` is a `Person.BusinessEntityID`; `ProductAssemblyID` and `ComponentID` are `ProductID`s.
- Table and column names are spelled as in `schema.sql`. Postgres would fold unquoted names to lower case,
  so the real source may report them differently.

### What the schema can't support

- **No real delivery estimate.** There is no ETA, shipment, tracking or advance notice. "Early" therefore
  rests on the due date, the supplier's usual lead time and the ship date, compared with work order start
  dates. `supplier_date` is a new Sepia-owned property that an action fills in. It isn't a source column.
- **No supplier delivery record.** Nothing records when each line arrived, so I can't work out a supplier's
  on-time rate. `CreditRating` isn't delivery performance, so I left reliability out.
- **No consumption rate or forecast.** Demand comes only from open work orders, so there's no "days of stock
  cover", and a shortage with no work order open yet doesn't show.
- **No issued or completed quantities on work orders.** A work order that has already started still counts
  in full, while its components may already have left stock. That can over-warn.
- **No unit conversion.** `BillOfMaterials` and `ProductVendor` have unit codes that vary by row, while
  `ProductInventory` and `PurchaseOrderDetail` have none, and no conversion table exists. I left `unit` off
  those quantities and held the codes in `unit_code`. The shortfall compares the numbers as they stand,
  assuming stock uses the BOM's unit and order lines use `ProductVendor`'s unit. The low-severity flag
  `units_differ` marks the lines where the two codes disagree, and I can't check the stock unit at all.
- **No way to reach a person.** The schema has names but no email or phone, and no lookup for `ContactTypeID`,
  so I can't pick the right contact. Contacts are shown for reading only, and the messaging system has to
  find the address from the supplier's account number.

### Security

- The levels are the spec's example levels, and `procurement` is the one compartment needed.
- Purchasing data is `internal` and `procurement`. Parts, BOM lines and work orders are `internal` with no
  compartment, so an agent needs only `procurement` to read everything the goal uses.
- Supplier contact names are `internal` and `procurement`, because only names are held.
- Language rules treat agents and people alike, so approval can only follow clearance. I assumed agents have
  `internal` and senior buyers `confidential`, so `record_supplier_date` needs an approver for agents and not
  for those buyers. It has that approver because a supplier's reply is untrusted and a false date could close
  a threat flag.

### The external system and its operations

These are proposals, because I don't know this firm's systems.

- `supplier_comms` is a messaging system that can reach a supplier given its ERP account number. Its level is
  `public`, because what it sends leaves the firm, so every field sent is listed in `releases`.
- `request_delivery_date` asks for a new date. It has eyes 0, so agents can run it at once, and can be safely
  repeated (`idempotent: true`), because a duplicate question does no harm.
- `request_expedite` asks the supplier to speed up for a budget. It needs one approver and isn't safe to repeat
  (`idempotent: false`), because it may commit money.
- Replies come back outside this system, and a person or agent records them with `record_supplier_date`.

### Thresholds and scope

- We ask a supplier for a date at most once every two days.
- An expedite budget is capped at 10% of the line's value, and a line can be expedited once.
- The severities are mine: `threatens_production` high, `delivery_late` and `needs_new_date` medium,
  `units_differ` low.
- Agents can't yet place a replacement order or reschedule a work order. Both need ERP write operations, which
  I left out to keep to the smallest system. `alternative_supply_options` shows the other suppliers, so a person
  can act on them.
- Left out as not needed for the goal: `ShipMethod` (cost only, nothing about speed), `EmployeeID` (the schema
  has no employee table), and most of `Product`, `Vendor` and `Person`.
