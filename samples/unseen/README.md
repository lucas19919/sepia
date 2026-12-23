# An unseen source

A made-up order system, for testing onboarding on a schema no model was written for. Its names are cryptic and partly
German, it declares no keys or links, and most of its 160 tables don't matter: logs, import leftovers, config, a stale copy
of the customers and an archive of old orders. Dates are sometimes text, amounts are in cents, status codes mean nothing on
their own, orders get soft-deleted, invoices get cancelled and part-paid, and a few orders point at customers who are gone.
It also holds what shouldn't come along: bank accounts and staff salaries. Its customers' contact addresses
come along only for payment reminders, and only finance, at confidential, reads them.

```bash
py -3 samples/unseen/seed.py
```

The goal to onboard it with:

> See which customers owe us money that's overdue, and what orders they still have open, so the finance team can chase them.

Each customer has a segment (`kd_grp`: industry, wholesale, trades, public sector or key accounts) and
each invoice paid in full the day it was paid (`rg_k.bez_dat`), for Analyse's days to get paid. Key accounts are
confidential, and so are their invoices and orders, so a finance clerk at internal neither sees nor counts them. Both
are drawn from a random sequence of their own, so every other value is as it was, and `answers.sql` still holds.

[answers.sql](answers.sql) holds what a good model has to get right, worked out by hand. `tests/agent/onboarding.py` runs the
whole thing with a real model, and the model never sees that file.

## Reminders

The model in `model/` has one action, `send_reminder`, which emails an overdue invoice's customer a payment reminder
through the mail system in `model/connectors/mail.yaml`. Every value in it comes from the invoice, and whoever sends it
adds at most a `note`. It goes alone for less than 5,000 still open, and with a person's approval above that, at most
once a week per invoice. Its login is `SEPIA_SOURCE_MAIL_DSN`, which the browser tests point at the fake mail server in
`tests/fakes/mail.py`, so no mail leaves the machine.

A customer's reply comes back onto the reminder it answers, when the login names the server's IMAP port: it shows on the
invoice's timeline and in Decided, as the customer wrote it, to whoever may read the invoice, and the sender's address
only to those cleared for the customer's contact. In the browser tests, `POST /_receive` on the fake mail server puts a
reply in its inbox.

## The order-to-cash showcase

[SHOWCASE.md](SHOWCASE.md) runs this sample from a fresh install to a measured result with one command: overdue
invoices routed to a team, reminders sent by an agent within its limits, and days to get paid for the invoices it
reminded against a 20% it left alone. `showcase/` holds its script, a stand-in for the agent's model, and the made-up
customers who pay, and queries 6 and 7 in `answers.sql` are its answer key. It's written up in
[docs/use-cases/order-to-cash.md](../../docs/use-cases/order-to-cash.md).
