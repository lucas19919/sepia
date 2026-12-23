# Showcase: master data and reporting

One customer across sales and billing, the conflicts between the two systems fixed through approvals and the outbox,
near duplicates reviewed by a person, a golden record that says where each value came from, and a board whose numbers
stay right as the two systems change, on crm, from a fresh install to the measured result. What it found is written up
in [docs/use-cases/master-data.md](../../docs/use-cases/master-data.md).

## Run it

You need Docker, and this repository. From its root, with nothing running yet:

```bash
sh deploy/crates/vendor.sh   # once, only where cargo is: the image then builds without fetching crates (see docs/operations.md)
docker compose -f compose.yaml -f samples/crm/showcase/compose.yaml run --rm showcase
```

That's the one command. It builds Sepia's image if there isn't one, starts the sales and billing systems inside Sepia's
container and seeds the story into them ([showcase/serve.sh](showcase/serve.sh)), starts Sepia with them, waits for the
first sync, and runs [showcase/run.py](showcase/run.py) once, which prints each step and ends with every measure and the
read it came from, checked against [answers.py](answers.py). On this PC it took under a minute from nothing, with the
image already built.

The image has to be built from a checkout with types made from several sources and possible duplicates. If yours is
older, build it once: `docker compose -f compose.yaml -f samples/crm/showcase/compose.yaml build sepia`. `SEPIA_IMAGE`
names the image, `sepia:local` unless it's set.

It's a stack of its own, `sepia-master-data`, with its own store and data, so it doesn't touch another install's. Sepia
keeps running afterwards on http://localhost:8080 (`SEPIA_PORT` moves it), for the browser. The showcase made three
people, and printed their passwords at its end, made up for the run. `SHOWCASE_PASSWORD` sets one for all three instead.

| Who | Sign-in | Cleared for | In the story |
|---|---|---|---|
| Lena | `lena` | everything, so she may manage Sepia | runs Sepia. The agents work for her |
| Nora | `nora` | confidential, sales and finance | revenue operations: reviews possible duplicates, approves every write the agents propose, and makes the board |
| Sam | `sam` | internal, sales | sales rep: public-sector firms are above him, and so are balances |

It runs once on an install. To run it again from nothing:

```bash
docker compose -f compose.yaml -f samples/crm/showcase/compose.yaml down -v
```

## The story

[seed.py](seed.py)'s `story` step writes 106 made-up firms into the two systems, each marked with its firm's number, so
[answers.py](answers.py) can work out every figure from the two systems' own rows:

| Firms | In | What should happen |
|---|---|---|
| 60 clean | both, under one account number and one address | one golden record each. 8 are in the public sector, which the model raises to confidential |
| 20 in conflict | both, but each system writes to a different address. Mail to sales' bounced at 6 | an agent proposes the address that wins, Nora approves, and the outbox writes it to the other system |
| 6 near numbers | both, the account number written differently, and billing's name misspelt | suggested as possible duplicates. Nora merges them, and an agent gives billing sales' number, so they join |
| 4 near names | both, billing misspelling the name | the same |
| 3 alike | both, with alike names in different countries | suggested, and Nora rejects them: they're two firms |
| 8 prospects | sales only | a customer each, with no golden record, since billing has nothing to join |
| 5 from the web | billing only | the same |

Then `later` changes both systems, as a week would: payments come in at 12 firms, 5 move segment in sales, a new firm
signs in both, and billing corrects an address by hand.

## What it does

Each step is done through Sepia's own API as the person who'd do it, or with Sepia's own commands:

1. **Settings,** as Lena: Nora and Sam, a Revenue operations team of the two, and routing. Conflicts go to the team, due
   in 5 days; firms without a golden record to Nora, due in 5. A model endpoint for the agents, priced at EUR 3 a
   million tokens in and EUR 15 out.
2. **The agents,** as Lena:
   - `reconciler` handles `GoldenCustomer.emails_disagree`. It proposes the address that wins: sales', unless mail to it
     bounced, and then billing's. It leaves 20% of conflicts alone, chosen at random, measured by
     `GoldenCustomer.agreeing_share`: the share of golden records whose two addresses agree.
   - `joiner` handles `Customer.not_joined`: a firm that's one record in both systems, but whose billing row doesn't hold
     sales' account number, so nothing joins them into a golden record. It proposes giving billing that number.
   - Every write either proposes waits for one person's approval: the model asks for it on each.
3. **Before:** golden records, customers, coverage, conflicts and possible duplicates, at Nora's clearance and at Sam's,
   each checked against `answers.py`.
4. **Nora reviews the possible duplicates** in Decisions, comparing each pair's country: she merges the ones that are
   one firm and rejects the ones that are two. Then Sepia syncs.
5. **The agents work through their lists,** a round at a time with `sepia-engine agents data/model --once`, the round
   the server runs every 30 seconds with `--agents`.
6. **Nora approves** what waits, in batches as Decisions offers them.
7. **The outbox** writes each fix to sales or billing, once, with `sepia-worker outbox data/model --once`. Then Sepia
   syncs.
8. **After:** the same figures for each of Nora and Sam, and the conflicts the reconciler worked and left, with the
   share of each now agreeing, each checked against `answers.py`.
9. **A board,** Customer master data, made by Nora and shared with Sam: golden records, by segment, what they owe by
   segment, coverage, open signals and decisions waiting. Each reader's charts are checked against `answers.py`.
10. **The systems change** with `seed.py later`, Sepia syncs, and the board is checked again, at both clearances.
11. **A person's part,** from Decided, and what the agents spent, against their caps.

## What stands in for what

Nothing leaves the machine, and the run says plainly where it isn't real:

- **Sales and billing** are the local servers in `tests/fakes/apis.py`, shaped like Salesforce's and Stripe's APIs and
  read through the same connectors. They run inside Sepia's container and keep their rows in its data volume, so they
  last through a restart. No real account is needed, and none is used.
- **The agents' model** is [showcase/model.py](showcase/model.py), an OpenAI-compatible endpoint that does the same with
  every piece of work it's given. It isn't a model and judges nothing, so the showcase measures Sepia's loop, not a
  model's judgement. It reports the tokens a model would have been sent, so spend and its cap work.
- **Nora's review** is a rule: a pair whose records hold the same country is one firm. A person would read more.
- **The firms** are made up, and so is the week `later` stands for.

## What to click

Sign in at http://localhost:8080 as each person, in a private window for the second:

- **Decisions**, as Nora: the conflicts routed to the team, what she approved and merged in Decided, and a golden
  record's page, with the system and row each value came from.
- **Analyse**, the Customer master data board, as Nora and as Sam. Sam sees it at his clearance: counted without the
  public sector, and without balances.
- **Home**, as Nora and as Sam: the reconciler's two groups and its effect, each a link to the records it's worked out
  over.
- **Build > Agents**, as Lena: each agent's task, limits, holdout, spend and record.

## The test

`cargo test -p sepia-worker --test all -- master::` takes the same steps through the engine, with the same stand-in
model and local servers, and checks the result against `answers.py` at both clearances
(`crates/worker/tests/master.rs`). It needs the containers from `deploy/docker-compose.yml`, and takes about three
minutes on this PC.
