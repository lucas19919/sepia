# AdventureWorks: a supply chain an agent can run

Microsoft's AdventureWorks sample, as a bicycle maker's purchasing and production data, with orders going to its
suppliers through a messaging system and requests for a delivery date by email. It's the sample where an agent
automates: it notices a part below its reorder point, drafts and sends an order within its limit with nobody asked,
asks a person above it, emails late suppliers, and records the dates they write back.

The supply chain showcase runs on it, from one command to its measured result: [SHOWCASE.md](SHOWCASE.md).

`adventureworks.dump` is Microsoft's data, under its own [MIT licence](LICENSE-adventureworks.txt).

## Setting it up

```sh
sh samples/adventureworks/seed.sh                      # restores the ERP into sample-erp, with its stock
py -3 tests/fakes/supplier.py --port 8794 --forever    # the suppliers' messaging system
```

Then sync with `SEPIA_SOURCE_ERP_DSN` for the ERP and `SEPIA_SOURCE_SUPPLIER_COMMS_DSN=http://127.0.0.1:8794?key=supplier-test-key`
for the suppliers, and run the outbox beside the server so orders go out. Requests for a date go to the mail server
`SEPIA_SOURCE_MAIL_DSN` names, an `smtp://` login with an IMAP port for the replies, such as the fake in
`tests/fakes/mail.py`. `app/e2e/samples.sh` does all of it and serves the sample on port 8793.

The dump has no inventory table, so `seed.sh` adds `production.productinventory` from `stock.sql`, shaped like
AdventureWorks' own, with quantities worked out from each part's number. Every restore gives the same stock. The ERP
has no email addresses either, so each supplier's order desk is its account number at `suppliers.example`
(`bindings.yaml`).

## What's in the model

- **Part** has its stock (the inventory summed over locations), its reorder point, and what's on its way: open ERP order
  lines plus orders drafted in Sepia. The flag `below_reorder_point` opens when stock is under the reorder point and
  what's on its way won't cover it, says what ordering what's short costs at the cheapest active supplier
  (`reorder_cost`), and suggests `draft_purchase_order`.
- **draft_purchase_order** makes a PurchaseOrder for the part, at a supplier's standard price. It needs no approval up
  to 2,000 USD and one person above that, worked out on the values when it's proposed and again when it's approved.
- **send_purchase_order** sends a draft through `supplier_comms.place_order`. A draft over the limit exists only
  because a person approved it, so sending needs nobody more. The supplier's own number comes back and goes on the
  order. The flag `not_sent` opens on a draft that hasn't gone yet.
- **SupplierMessage** is what suppliers answer, read on each sync. **record_supplier_reply** puts the date a supplier
  gave on the order.
- **OrderLine** is late when it's open and past its due date (`delivery_late`, worth what's on it), and threatens
  production when work orders need more of its part than stock and sooner deliveries cover before it arrives.
  **ask_supplier_for_date** emails the supplier's order desk through `mail.delivery_date_request`, with every value from
  the line. The reply comes back onto the line's history, and **record_supplier_date** puts the date it gives on the
  line: alone for whoever is cleared for confidential, with one person's approval for whoever is cleared only for internal. `dated_share` is the share of lines with a
  date from their supplier, the chaser's measure in the showcase.
- Asking to expedite stays as it was, to the suppliers' messaging system.

## An agent for it

```json
{
  "id": "buyer",
  "task": "Keep parts in stock. When one is below its reorder point, draft an order from an active supplier for at least what's short, send it, note what you did, and check two days later whether the supplier answered. Record the date the supplier gives.",
  "trigger": { "flags": ["Part.below_reorder_point"] },
  "level": "confidential",
  "compartments": ["procurement", "finance"],
  "most_runs_per_day": 20
}
```

It's cleared for finance because prices are. `answers.sql` says what it should find: 17 parts to order, three of them
small enough to order alone, and the supplier each should go to (query 8). Queries 9 and 10 give the late lines and
those that put production at risk, before and after suppliers answer, and which suppliers answer, the same as
`showcase/suppliers.py` draws them.
