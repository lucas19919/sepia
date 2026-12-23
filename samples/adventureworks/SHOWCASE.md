# Showcase: supply chain

Parts below their reorder point ordered within a budget, late suppliers chased by email and their answers read back, and
production at risk on a board, on AdventureWorks, from a fresh install to the measured result. What it found is written
up in [docs/use-cases/supply-chain.md](../../docs/use-cases/supply-chain.md).

## Run it

You need Docker, and this repository. From its root, with nothing running yet:

```bash
sh deploy/crates/vendor.sh   # once, only where cargo is: the image then builds without fetching crates (see docs/operations.md)
docker compose -f compose.yaml -f samples/adventureworks/showcase/compose.yaml run --rm showcase
```

That's the one command. It builds Sepia's image if there isn't one, restores AdventureWorks into the stack's own sample
ERP, with its stock ([showcase/seed.sh](showcase/seed.sh)), starts Sepia with it and the suppliers' messaging system,
waits for the first sync, and runs [showcase/run.py](showcase/run.py) once, which prints each step and ends with every
measure and the read it came from, checked against [answers.sql](answers.sql). On this PC it took 7 minutes from
nothing, with the image already built.

It's a stack of its own, `sepia-supply-chain`, with its own store, sample ERP and data, so it doesn't touch another
install's. Sepia keeps running afterwards on http://localhost:8080 (`SEPIA_PORT` moves it), for the browser. The
showcase made three people, and printed their passwords at its end, made up for the run. `SHOWCASE_PASSWORD` sets one
for all three instead.

| Who | Sign-in | Cleared for | In the story |
|---|---|---|---|
| Lena | `lena` | everything, so she may manage Sepia | runs operations and Sepia. The agents work for her |
| Marta | `marta` | confidential, procurement and finance | purchasing lead: approves what the agents propose above their limits, and owns production risk |
| Ben | `ben` | internal, procurement | buyer: prices are above him, and so are suppliers with the lowest credit rating and everything ordered from them |

It runs once on an install. To run it again from nothing:

```bash
docker compose -f compose.yaml -f samples/adventureworks/showcase/compose.yaml down -v
```

## What it does

Each step is done through Sepia's own API as the person who'd do it, or with Sepia's own commands:

1. **Settings,** as Lena: Marta and Ben, a Purchasing team of the two, and routing. Parts to order go to Purchasing, due
   in 3 days; late deliveries to Purchasing, due in 7; lines that put production at risk to Marta, due in 2. A model
   endpoint for the agents, priced at EUR 3 a million tokens in and EUR 15 out.
2. **The agents,** as Lena:
   - `buyer` handles `Part.below_reorder_point` and `PurchaseOrder.not_sent`. It drafts an order for what's short from
     the supplier the model picks, and sends it. The model lets an order up to 2,000 USD go without a person; above
     that, Marta approves the draft. It runs at most 40 actions a day without a person.
   - `chaser` handles `OrderLine.delivery_late`. It emails the line's supplier for a delivery date, and when the reply
     comes back, records the date it gives. It runs at most 25 actions a day without a person, and leaves 20% of late
     lines alone, chosen at random, measured by `OrderLine.dated_share`: the share of late lines with a date from their
     supplier.
3. **Before:** what's to order and what it costs, what's late, and what production is at risk, at Marta's clearance and
   at Ben's, each checked against `answers.sql`.
4. **The agents work through their lists,** a round at a time with `sepia-engine agents data/model --once`, the round
   the server runs every 30 seconds with `--agents`.
5. **Marta approves** what waits, in batches of up to 100, as Decisions offers them.
6. **The buyer sends the orders Marta approved,** once the outbox's check of signals has found the new drafts.
7. **The outbox** sends each order to the suppliers' messaging system and each request for a date to the mail server,
   with `sepia-worker outbox data/model --once`.
8. **The suppliers answer:** [showcase/suppliers.py](showcase/suppliers.py) reads the requests the mail server took, as
   each supplier's order desk would, and puts their replies in the purchasing inbox. The outbox reads them back over
   IMAP, each onto the request it answers, and the chaser reads each one and records the date it gives, which waits for
   Marta once its 25 for the day are used. Then Sepia syncs.
9. **After:** for each of Marta and Ben, what's left to order, how many late lines the chaser worked and left, and the
   share of each with a date from the supplier, what's late and what puts production at risk now that the dates are
   known, and the orders, each from the supplier and for the quantity `answers.sql` gives. Each figure is checked
   against queries 8, 9 and 10 in `answers.sql`, worked out from the ERP itself.
10. **A person's part,** from Decided: what each agent did without a person, and what Marta approved. And what the
    agents spent, against their caps.
11. **A board,** Supply chain, made by Marta and shared with Ben: lines that put production at risk, by supplier, the
    share of late lines with a date, parts to order, open signals and decisions waiting.

## What stands in for what

Nothing leaves the machine, and the run says plainly where it isn't real:

- **The agents' model** is [showcase/model.py](showcase/model.py), an OpenAI-compatible endpoint that does the same with
  every piece of work it's given: the buyer drafts and sends, the chaser asks, and reads the date in the reply. It isn't
  a model and judges nothing, so the showcase measures Sepia's loop, not a model's judgement. It reports the tokens a
  model would have been sent, so spend and its cap work. Any OpenAI-compatible endpoint can take its place in Settings.
- **The mail server** is the fake in `tests/fakes/mail.py`, which keeps what it's sent and serves an IMAP inbox. It runs
  inside the showcase's container, and stops when it ends.
- **The suppliers' messaging system** is the fake in `tests/fakes/supplier.py`, which takes the orders and confirms
  them.
- **The suppliers** are [showcase/suppliers.py](showcase/suppliers.py)'s: three in four answer, chosen by their account
  number, and nine in ten of their replies give a date, 3 to 30 days from today. So whether a supplier answers is made
  up. What the run shows is that Sepia asks, reads the answer back onto the right line, records it, and measures it
  against a holdout, at each reader's clearance.
- **Each supplier's order desk** is its account number at `suppliers.example`, from `bindings.yaml`, since the ERP has
  no email addresses.
- **Time** is moved, not waited for: every reply goes in at once, as if each supplier had answered within the week.
- **The data** is AdventureWorks', with the stock `stock.sql` adds, since the dump has none.

## What to click

Sign in at http://localhost:8080 as each person, in a private window for the second:

- **Home**, as Marta and as Ben: the chaser's groups, the share of each with a supplier's date, each figure a link to
  the lines it's worked out over. Ben's are counted without the raised suppliers.
- **Decisions**, as Marta: the lines that put production at risk, routed to her, the Purchasing team's open work, and
  Decided, with what she approved and what went alone. A late line's history shows the email that went and the
  supplier's reply.
- **Analyse**, the Supply chain board, as Marta and as Ben.
- **Build > Agents**, as Lena: each agent's task, limits, holdout, spend and record.
- **Settings**, as Lena: the people, the team, routing and the model endpoint.

## The test

`sh scripts/test.sh quick supply::` takes the same steps through the engine, with the same stand-in model, suppliers and
fake mail server, on a copy of AdventureWorks cut to fewer late lines, and checks the result against `answers.sql` at
both clearances (`crates/worker/tests/supply.rs`). It needs the containers from `deploy/docker-compose.yml`, and takes
under three minutes on this PC.
