# Showcase: sanctions screening

Every shipment of the last 12 months screened against a sanctions list, through ownership chains and ship-to-ship
transfers, with near matches across types confirmed by a person as links, each hit seen at its path's clearance, and a
goal agent that finds what no rule caught, on maritime, from a fresh install to the measured result. What it found is
written up in [docs/use-cases/sanctions-screening.md](../../docs/use-cases/sanctions-screening.md).

## Run it

You need Docker, and this repository. From its root, with nothing running yet:

```bash
sh deploy/crates/vendor.sh   # once, only where cargo is: the image then builds without fetching crates (see docs/operations.md)
docker compose -f compose.yaml -f samples/maritime/showcase/compose.yaml run --rm showcase
```

That's the one command. It builds Sepia's image if there isn't one, seeds maritime into the stack's own sample ERP and
its sanctions list into a folder, starts Sepia with them, waits for the first sync, and runs
[showcase/run.py](showcase/run.py) once, which prints each step and ends with every measure and the read it came from,
checked against [answers.sql](answers.sql). `SEPIA_IMAGE` names another image of Sepia to run, such as one built from a
branch.

It's a stack of its own, `sepia-screening`, with its own store, sample ERP and data, so it doesn't touch another
install's. Sepia keeps running afterwards on http://localhost:8080 (`SEPIA_PORT` moves it), for the browser. The
showcase made three people, and printed their passwords at its end, made up for the run. `SHOWCASE_PASSWORD` sets one
for all three instead.

| Who | Sign-in | Cleared for | In the story |
|---|---|---|---|
| Lena | `lena` | everything, with screening, so she may manage Sepia | head of compliance, who runs Sepia. The agent works for her |
| Nadia | `nadia` | confidential, screening | screening analyst: reviews possible matches, owns the hits |
| Tom | `tom` | internal | chartering: may read shipments, vessels, companies and the list, and no people |

It runs once on an install. To run it again from nothing:

```bash
docker compose -f compose.yaml -f samples/maritime/showcase/compose.yaml down -v
```

## What it does

Each step is done through Sepia's own API as the person who'd do it, or with Sepia's own commands:

1. **Settings,** as Lena: Nadia and Tom, a Screening team of Nadia, and routing: sanctions hits go to Screening, due in
   2 days.
2. **Before:** the hits Nadia sees and the hits Tom sees, with the tonnes of our cargo on them, each checked against
   `answers.sql`. The key has 14. Sepia reaches 11 of them before anyone confirms a match: the 7 found by an
   identifier, the 3 through ownership chains, and BLUE HERON, found by its old name. Tom sees those whose path runs
   through no person: one of the 11 runs through a man found by his passport. He sees no tonnes: what's at stake on a
   rule's signals needs everything the rule reads, and this rule reads people.
3. **Possible matches,** in Decisions. After the first sync, Sepia suggested that four list entries may be records of
   ours: AL-NOOR may be our AL NOUR (a similar name, and an IMO with two digits swapped), TALASSA NAVIGATION may be
   Thalassa Navigation (a misspelt name), Aleksandr Petrovich VOLKOV may be Alexander Wolkow (a transliterated name),
   and Ivan SOKOLOV may be our Ivan Sokolov. Tom sees only the first two: the others are people, which he can't read.
   Nadia opens each, confirms the first three, saying why, and rejects the last: a namesake, born decades later.
   Screening follows each confirmed link at once.
4. **After:** Nadia sees all 14 hits, and Tom the 12 whose path runs through no person. The two he doesn't see run
   through Kemal Aydinoglu, found by passport, and Alexander Wolkow, whom Nadia just confirmed. Every hit is in the
   Screening team's inbox, due in 2 days.
5. **A goal agent,** `watcher`, as Lena: its standing goal is shipments exposed to sanctions that no rule caught. It
   reads the stakes still held by exposed companies, adds them up by the company they're in, and finds Corvina
   Shipholding: Korvex, which is listed, holds 30%, and Meltem, which Korvex owns outright, 25%. No single stake is
   half, so the rule, which follows control a stake of half or more at a time, doesn't catch it. Corvina owns NORTHERN
   LARK, which loaded one of our cargoes about 48 days ago. The agent opens one piece of work on that shipment, with the
   stakes, the shipment and the path from it to Korvex as its evidence. A day later it runs again, finds the same, and
   adds a note to the open work instead of opening it twice.
6. **A board,** Sanctions screening, made by Nadia and shared with Tom: the open signals and the exposed shipments. Tom
   sees it at his clearance. Possible matches stay in Decisions, which a board doesn't show.
7. **The measured result:** coverage, risk and a person's part, before and after.

## What stands in for what

Nothing leaves the machine, and the run says plainly where it isn't real:

- **The agent's model** is [showcase/model.py](showcase/model.py), an OpenAI-compatible endpoint that makes the same
  reads on every run: the stakes, the shipments, the path, and the work. The sum of the stakes is the one thing it
  works out itself, and it writes no number. It isn't a model and judges nothing, so the showcase measures Sepia's loop,
  not a model's judgement. Any OpenAI-compatible endpoint can take its place in Settings.
- **Nadia's decisions** are the run's: it confirms the three the answer key says are the same, and rejects the namesake,
  with a note each. In the browser, she'd read the same view.
- **The list** is the sample's, shaped like an OpenSanctions export, as is everything else in maritime: made up.
- **Time** is moved for the agent's second run, by setting when it last looked to a day ago.
- **Slack approvals** aren't used.

## What to click

Sign in at http://localhost:8080 as each person, in a private window for the second:

- **Decisions**, as Nadia: the hits waiting, each with the path that explains it. On a fresh install, before the run
  decides them, possible matches wait here too, and open beside the queue as the two records side by side, what
  matched, and what confirming does.
- **A record a match was confirmed on,** such as the vessel AL NOUR: it says it was confirmed as the same as the list
  entry AL-NOOR, by whom, when and why, and the entry is among its links. Decided lists actions' decisions, not
  matches.
- **Home** and **Work**, as Nadia: the Screening team's hits, each due in 2 days, and the agent's find, routed to Lena.
- **A shipment** of a hit, as Nadia and as Tom: its signal, and the path through the vessel and its owners to the list
  entry. On one through a person, Tom sees no signal at all, and nothing counts it.
- **Analyse**, the Sanctions screening board, as Nadia and as Tom.
- **Build > Agents**, as Lena: the watcher's goal, limits and record.

## The test

`sh scripts/test.sh quick screening::` takes the same steps through the engine, with the same stand-in model, on its own
copy of maritime, and checks the result against `answers.sql` at both clearances, and that one cleared for confidential
without screening sees neither a passport nor a person's hits (`crates/worker/tests/screening.rs`). It needs the
containers from `deploy/docker-compose.yml`.
