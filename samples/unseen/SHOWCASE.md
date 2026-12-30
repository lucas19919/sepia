# Showcase: order to cash

Overdue invoices routed to the team that owns them, reminders sent by an agent within its limits, and days to get paid
against a holdout, on the unseen sample, from a fresh install to the measured result. The orders, the customers and what
they pay are made up, and a script stands in for the agent's model. What it found is written up in
[docs/use-cases/order-to-cash.md](../../docs/use-cases/order-to-cash.md).

## Run it

You need Docker, and this repository. From its root, with nothing running yet:

```bash
docker compose -f compose.yaml -f samples/unseen/showcase/compose.yaml run --rm showcase
```

That's the one command. It downloads Sepia's image if there isn't one, starts Sepia with the unseen sample as
`docker compose up` does, waits for the first sync, and runs [showcase/run.py](showcase/run.py) once, which prints each
step and ends with every measure and the read it came from, checked against [answers.sql](answers.sql). It takes about 7
minutes, once the image is there.

Sepia keeps running afterwards on http://localhost:8080 (`SEPIA_PORT` moves it), for the browser. The showcase made
three people, and printed their passwords at its end, made up for the run. `SHOWCASE_PASSWORD` sets one for all three
instead.

| Who | Sign-in | Cleared for | In the story |
|---|---|---|---|
| Lena | `lena` | everything, so she may manage Sepia | runs receivables and Sepia. The agent works for her |
| Ida | `ida` | confidential, finance | finance senior: approves what the agent proposes, and sees key accounts |
| Tom | `tom` | internal, finance | finance clerk: key accounts' invoices are above him, so he neither sees nor counts them |

It runs once on an install. To run it again from nothing:

```bash
docker compose -f compose.yaml -f samples/unseen/showcase/compose.yaml down -v
```

## What it does

Each step is done through Sepia's own API as the person who'd do it, or with Sepia's own commands:

1. **Settings,** as Lena: Ida and Tom, a Receivables team of the two, and routing, so every overdue invoice's work goes
   to Receivables, due in 14 days. A model endpoint for the agent, priced at EUR 3 a million tokens in and EUR 15 out.
2. **The agent,** as Lena: `chaser` handles `Invoice.overdue`, runs at most 25 actions a day without a person, may spend
   EUR 40 a month, and leaves 20% of its invoices alone, chosen at random, measured by `Invoice.days_to_get_paid`.
3. **Before:** what's overdue and at stake, at Ida's clearance and at Tom's, and how many overdue invoices the order
   system's own dunning ever reached.
4. **The agent works through its list,** a round at a time with `sepia-engine agents data/model --once`, the round the
   server runs every 30 seconds with `--agents`. Each overdue invoice it meets falls in its worked group or its holdout.
   For each one it works, it proposes `send_reminder`. Under 5,000 the model lets a reminder go without a person, until
   the agent's 25 for the day are used; the rest wait for a person.
5. **Ida approves** what waits, in batches of up to 100, as Decisions offers them.
6. **The outbox** sends each reminder to the mail server, with `sepia-worker outbox data/model --once`.
7. **Time moves on 90 days:** [showcase/customers.py](showcase/customers.py) reads the reminders the mail server took,
   as the customers would, and writes what they paid into the order system. Then Sepia syncs it.
8. **After:** for each of Ida and Tom, days to get paid for the invoices the agent worked and those it left alone, how
   many are still overdue, what's at stake, the baseline from the year before Sepia, and what's overdue now. Each figure
   is checked against queries 6 and 7 in `answers.sql`, worked out from the order system itself.
9. **A person's part,** from Decided: how many reminders went without a person, and how many a person approved. And
   what the agent spent, against its cap.
10. **A board,** Order to cash, made by Ida and shared with Tom: what's overdue, by currency, days to get paid by
    segment, open signals and decisions waiting.

## The stand-ins

Nothing leaves the machine:

- **The agent's model:** [showcase/model.py](showcase/model.py) proposes the reminder on every piece of work it's given,
  and reports the tokens a model would have been sent. Any OpenAI-compatible endpoint can take its place in Settings.
- **The mail server:** `tests/fakes/mail.py` keeps what it's sent, inside the showcase's container.
- **The customers:** [showcase/customers.py](showcase/customers.py). One reminded pays in full with a chance of 85%, 3
  to 21 days later, and one not reminded with a chance of 50%, 20 to 90 days later. The payments are written at once,
  dated up to 90 days ahead, so the agent's groups count them all, and the baseline's "since" only those up to today.

## What to click

Sign in at http://localhost:8080 as each person, in a private window for the second:

- **Home**, as Ida and as Tom: the agent's groups, days to get paid for each, against the baseline, each figure a link
  to the invoices it's worked out over. Tom's are counted without key accounts.
- **Decisions**, as Ida: the Receivables team's open work, and Decided, with the reminders she approved and those that
  went alone.
- **Analyse**, the Order to cash board, as Ida and as Tom. Analyse's Compare with shows the holdout too.
- **Build > Agents > chaser**, as Lena: its task, limits, holdout, spend and record.
- **Settings**, as Lena: the people, the team, routing and the model endpoint.

## The test

`sh scripts/test.sh quick showcase::` takes the same steps through the engine, with the same stand-in model, customers
and fake mail server, on a copy of the unseen source cut to about 170 of its overdue invoices, so it runs with the rest
of the tests, and checks the measured result against `answers.sql` on that copy at both clearances
(`crates/worker/tests/showcase.rs`). It needs the containers from `deploy/docker-compose.yml`.
