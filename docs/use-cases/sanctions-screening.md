# Sanctions screening: every shipment against the list, through owners, transfers and near matches

A shipping company's compliance team wants three things: every shipment of the last 12 months screened against a
sanctions list, not only by the vessel's name but through who owns and manages it, through ship-to-ship transfers and
through the vessel's old names; the near matches a person must judge, where a list entry spells a name differently or
gets a digit wrong, put to a person once and remembered; and each hit shown to whoever may read the path that explains
it, and to nobody else. This chapter runs that on maritime, from a fresh install, and says what Sepia measured.

Every number here comes from one run of [samples/maritime/SHOWCASE.md](../../samples/maritime/SHOWCASE.md) on
5 December 2026. Each says the
read it came from, which gives it again on that install, and each was checked against `samples/maritime/answers.sql`,
worked out from the ERP and the list themselves.

**What's real and what isn't.** Everything in maritime is made up: the ERP's 976 bookings, 321 vessels, 241 companies
and 50 people, and a sanctions list of 234 entries (96 companies, 75 vessels, 63 people) shaped like an OpenSanctions
export. The goal agent's model is a stand-in that makes the same reads on every run, so this measures Sepia's loop, not
a model's judgement. Nadia's decisions are the run's, the ones the answer key says are right. And time was moved for the
agent's second run, not waited for.

## The problem

The ERP has the bookings, the vessels that carried them, the companies that own, manage and operate those vessels, who
holds stakes in those companies, the vessels' old names and their ship-to-ship transfers. The list has names and some
identifiers: IMO numbers, registration numbers, passports. Nothing joins the two. Before Sepia, someone compares names
by hand, vessel by vessel, and a name spelt differently, a digit swapped in an IMO, or an owner two companies up isn't
found.

In the last 12 months, 320 shipments carried 14,256,000 tonnes of our cargo. The answer key finds 14 of them exposed,
and one more that no single rule catches:

| How it's exposed | Shipments | Found by |
|---|---|---|
| The vessel, or its owner, manager or operator, is on the list by an identifier | 7 | Sepia, at once |
| Through an ownership chain, a stake of half or more at a time | 3 | Sepia, at once |
| The vessel is listed under an old name | 1 (BLUE HERON) | Sepia, at once |
| A near match a person must confirm: a misspelt company, a vessel with two IMO digits swapped, a transliterated name | 3 | Sepia suggests, a person confirms |
| Stakes that each fall under half, but add up past it | 1 | the goal agent |

## How Sepia works on it

- **The model** (`samples/maritime/model/ontology.yaml`) says a shipment touched sanctions when its vessel, or any party
  behind it, is exposed, directly or through a transfer with an exposed vessel while our cargo was on board, and raises
  a signal on each, with its tonnes as what's at stake (`touched_sanctions`, `value: "quantity"`). People and their
  stakes are confidential and only for screening, and so are their passports, said openly in the model.
- **Near matches across types.** After each sync, Sepia compares the list's entries that aren't yet linked with the
  vessels, companies and people they could be, by name, word by word with transliterations folded, and by identifiers
  of the same shape. Each suggestion waits in Decisions, with what matched, the two records side by side and what
  confirming does. Only a person decides one, and a confirmation says why. A confirmed match becomes a link, with who
  confirmed it and why, and screening follows it at once. A rejected one is remembered and never suggested again.
- **Evidence per path.** Each hit keeps the path that explains it, such as shipment, vessel, owner, owner's owner, list
  entry, and its clearance is that path's, not the rule's. So a hit through companies alone shows to chartering, while
  one through a person shows only to those cleared for people. A hit whose path a reader can't read is neither shown nor
  counted for them, anywhere.
- **Who handles what,** in Settings: sanctions hits go to the Screening team, due in 2 days.
- **A goal agent,** `watcher`, works for Lena, the head of compliance. Its standing goal is exposure no rule catches. It
  reads with the same guard as a person, and opens work only with the reads that show it.
- **A board,** Sanctions screening, made by Nadia and shared with Tom, who reads it at his own clearance.

## What we did

One command from a fresh install (`docker compose -f compose.yaml -f samples/maritime/showcase/compose.yaml run --rm
showcase`), which took 52 seconds on this PC, seeding maritime and Sepia's first sync included:

1. Set up the people, the Screening team and routing, through Sepia's API as Lena.
2. Read the hits as Nadia, the screening analyst, cleared for confidential and screening, and as Tom, in chartering,
   cleared for internal.
3. Nadia went through the four possible matches Sepia had suggested: she confirmed AL-NOOR as our AL NOUR (a similar
   name, and an IMO with two digits swapped), TALASSA NAVIGATION as Thalassa Navigation (a misspelt name) and Aleksandr
   Petrovich VOLKOV as Alexander Wolkow (a transliterated name), each with a note, and rejected Ivan SOKOLOV, a namesake
   of our Ivan Sokolov born decades later. Each confirmation opened its signal at once.
4. Read the hits again, at each person's clearance.
5. Ran the goal agent, then ran it again a day later.
6. Made the board and shared it with Tom.

## What we measured

### Coverage

| | Before | After |
|---|---|---|
| Exposed shipments Nadia sees | 11 of 15 | 15 of 15 |
| Hits Tom sees | 10 | 12 |
| Hits in the Screening team's inbox | 11 | 14, each due in 2 days |

Read: `flags {"type":"Shipment","rule":"touched_sanctions"}` as each, and `work {}` as Nadia. `answers.sql` queries 2
to 7 give the same from the ERP and the list.

Before anyone decided anything, Sepia reached 11 of the 14 the rule should catch: the 7 by an identifier, the 3 through
ownership chains, and BLUE HERON by its old name. The 3 near matches Nadia confirmed brought it to 14. The agent found
the 15th: Corvina Shipholding, held 30% by Korvex, which is listed, and 25% by Meltem, which Korvex owns outright. No
single stake is half, so the rule, which follows control a stake of half or more at a time, doesn't catch it. Corvina
owns NORTHERN LARK, which loaded one of our cargoes 48 days before the run. The agent opened one piece of work on that
shipment, with the stakes, the shipment and the path to Korvex as its evidence, and on its second run found the same and
added a note instead of opening it twice (`work {"owner":"agent:watcher"}`, `answers.sql` query 7).

### Risk

| | Nadia |
|---|---|
| Tonnes of our cargo on hits, before | 437,000 |
| After Nadia's three confirmations | 573,500 |
| On the shipment the agent found | 38,000 more |

Read: `flags {"type":"Shipment","counts":true}`, the rule's `value`, and `answers.sql` query 2. Tom sees no tonnes at
all: what's at stake on a rule's signals is shown only to someone cleared for everything the rule reads, and this rule
reads people. He sees his hits, and not what's on them.

### Who sees what

Tom sees 12 of the 14 hits: every one whose path runs through vessels, companies and the list. The two he doesn't see run
through a person, Kemal Aydinoglu, found by his passport, and Alexander Wolkow, whom Nadia confirmed. They're neither
shown nor counted for him, and neither is a possible match with a person in it: he saw 2 of the 4. One cleared for
confidential without screening sees neither a passport nor a person's hits (`sh scripts/test.sh quick screening::`).

### The time a person spends

Nadia made 4 decisions, each from one view of the two records and what matched. Before, finding those 3 near matches
meant comparing every vessel, company and person by name against every list entry, and knowing to look two companies
up the ownership chain. A scripted run can't measure minutes, so we don't give any: what it measures is 4 decisions
where there were 234 list entries to compare against 612 vessels, companies and people.

## Seeing it

Sign in as Nadia, then as Tom in a private window:

- **A record a match was confirmed on,** such as the vessel AL NOUR, says it was confirmed as the same as the list
  entry AL-NOOR, by Nadia, when and why, and the entry is among its links.
- **Home** and **Work** show the Screening team's 14 hits, each due in 2 days.
- **A shipment** of a hit shows its signal and the path that explains it, step by step to the list entry. On one
  through a person, Tom sees no signal at all.
- **Analyse, Sanctions screening** shows the open signals and the exposed shipments, for Tom at his clearance.
- **Build, Agents,** as Lena, shows the watcher's goal, limits and record.

## What it doesn't show

- A model's judgement: the stand-in makes the same reads every run, and works out only the sum of the stakes.
- A real list or real parties: both are made up, and so is how often names are misspelt.
- Undoing a confirmed match from the browser: it's a link with who and why, and removing it is for later.
- A hold on the next booking: maritime's model has no action yet, so the work is a person's.
