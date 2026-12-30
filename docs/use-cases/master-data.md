# Master data: one customer across sales and billing, and reports that stay right

A firm's revenue operations team wants three things: each customer to be one record, whichever system it's in; where
sales and billing disagree, the right value written back to the system that's wrong, without anyone retyping it; and
reports on customers whose numbers are right today and still right after next week's changes. This chapter runs that on
crm, from a fresh install, and says what Sepia measured.

Every number here comes from one run of [samples/crm/SHOWCASE.md](../../samples/crm/SHOWCASE.md) on 5 December 2026. Each says the read it came from, which gives it
again on that install, and each was checked against `samples/crm/answers.py`, worked out from the two systems' own rows.

**What's real and what isn't.** Sales and billing are local servers shaped like Salesforce's and Stripe's APIs, read and
written through the same connectors a real install uses, but no real account was used and nothing left the machine. The
106 firms are made up, and so is the week that changes them. The agents' model is a stand-in that does the same with
every piece of work, so this measures Sepia's loop, not a model's judgement. And the person reviewing possible duplicates
is a rule: a pair whose records hold the same country is one firm. What the run shows is that Sepia keeps each firm one
record across two systems, puts what it isn't sure of in front of a person, writes each agreed fix back through its
outbox, and keeps a board right as the systems change, at each reader's clearance.

## The problem

Sales holds accounts and their contacts; billing holds customers, their balances and invoices. Each has its own id for
a firm, and they share only what people typed into both: an account number and an email address. Before Sepia, at the
revenue operations steward's clearance:

| | Nora, revenue operations | Sam, sales rep | Read |
|---|---|---|---|
| Customer records | 99 | 91 | `metric {"name":"Customer.customer_count"}` |
| Golden records: one row joined from both systems | 80 | 72 | `metric {"name":"GoldenCustomer.golden_count"}` |
| Customers with one golden record | 60.61% | 57.14% | `metric {"name":"Customer.golden_share"}` |
| Firms whose two systems write to different addresses | 20 | 20 | `flags {"type":"GoldenCustomer","counts":true}` |
| What those firms owe | USD 282,000.00 | not shown | the same, the rule's `value` |
| Possible duplicates waiting for a person | 13 | 13 | `decisions {"kind":"duplicate"}` |

Sam's counts are lower because public-sector firms are confidential, and he's cleared for internal. He neither sees them
nor counts them, anywhere in this chapter. Balances are confidential to finance, so he sees no money at all.

Behind those figures:

- **20 firms are in both systems under one account number, but each system writes to a different address.** Sepia can't
  be sure they're one firm, so their rows wait in quarantine and they have no customer record at all, though the
  golden record, joined on the account number alone, still shows them. At 6, mail to the sales address has bounced.
- **13 pairs look like one firm twice:** 6 whose account number is written differently in billing (`ESTUARY MEDIA`,
  `sepia 2081`), 4 whose name billing misspelt, and 3 with alike names in different countries, which are two firms.
- **13 firms are in one system only:** 8 prospects in sales, 5 customers who signed up on the web in billing.

## How Sepia works on it

- **The model** (`samples/crm/ontology.yaml`) merges a firm's rows from both systems into one `Customer` by its account
  number and email, and quarantines rows that match on one and disagree on the other. `GoldenCustomer` is a second type,
  joined from both systems on the account number (`sources: [crm, billing]` in `bindings.yaml`): its name, segment and
  sales address come from sales, its billing address and balance from billing, and each value names the system and row
  it came from.
- **Its rules:** `emails_disagree` raises a signal for each golden record whose two addresses differ, with what the firm
  owes as its value. `not_joined` raises one for a firm that's one customer in both systems but has no golden record,
  because billing doesn't hold sales' account number.
- **Its actions,** each waiting for one person's approval and written through the outbox: `use_sales_email` writes
  sales' address to the billing customer, `use_billing_email` writes billing's to the sales contact, and
  `copy_account_number_to_billing` gives billing sales' account number. Each says, in `use_when`, when it's the right
  one: sales' address wins unless mail to it bounced.
- **What reaches each system:** the model keeps customers at internal and public-sector firms at confidential. An action
  writes to another system, so the model releases to each only the fields its write needs: to billing, the customer's
  id, sales' address and account number; to sales, the contact's id and billing's address. A public-sector firm's
  record stays above that release: the guard refuses to write anything of a raised record to a system cleared for less,
  even a released field, so no public-sector firm is in a conflict in this story.
- **Possible duplicates** are suggested by Sepia (alike names, or account numbers equal once spaces and punctuation are
  dropped) and decided by a person, never by an agent, comparing the two records side by side.
- **Who handles what,** in Settings: conflicts go to the Revenue operations team, Nora and Sam, due in 5 days; firms with no
  golden record go to Nora.
- **Two agents.** `reconciler` handles conflicts, and leaves 20% of them alone, chosen at random, so what it does can be
  told from what would have happened anyway, measured by the share of golden records whose addresses agree
  (`GoldenCustomer.agreeing_share`). `joiner` handles firms with no golden record. Each runs at most 50 actions a day
  and spends at most EUR 20 a month on its model.
- **A board,** Customer master data, made by Nora and shared with Sam, who reads it at his own clearance.

## What we did

One command from a fresh install (`docker compose -f compose.yaml -f samples/crm/showcase/compose.yaml run --rm
showcase`), which took 54 seconds on this PC with the image built, seeding the two systems included:

1. Set up the people, the team, routing, the agents' model and the agents, through Sepia's API as Lena, who runs Sepia.
2. Nora reviewed the 13 possible duplicates: she merged 10, which held the same country, and rejected 3, which didn't.
   Sepia synced, so each merged firm took its values from both its rows.
3. The agents worked their lists in 2 rounds, 3 seconds. The reconciler met all 20 conflicts, worked 16 and left 4
   alone, and proposed sales' address for 11 and billing's for the 5 whose sales mail had bounced. The 10 merged firms
   now had no golden record, since billing still held its own spelling of their number, and the joiner proposed giving
   billing sales' number for each.
4. Nora approved all 26 proposals, in 3 batches.
5. The outbox made 26 writes to the two systems, each once. Sepia synced.
6. Nora made the board and shared it with Sam. Both read it.
7. A week passed in the two systems: payments came in at 12 firms, 5 moved segment in sales, a new firm signed in both,
   and billing corrected one of the conflicts left alone, by hand. Sepia synced, and both read the board again.

## What we measured

### Coverage: customers with one golden record

| | Nora | Sam |
|---|---|---|
| Before | 60.61%, of 99 customers | 57.14%, of 91 |
| After the review and the fixes | **81.90%, of 105** | **80.41%, of 97** |
| After the week's changes | 82.24%, of 107 | 80.81%, of 99 |
| Firms that are one customer in both systems with no golden record | 0, 0, 0 | 0, 0, 0 |

Read: `metric {"name":"Customer.golden_share"}`, and `flags {"type":"Customer","counts":true}` for the last row. The
customers grew because 16 conflicts fixed let 16 firms out of quarantine, and fell by the 10 Nora merged. The 19% left
without a golden record are the firms in only one system, which have nothing to join, and the conflicts left alone. Every
firm that's in both systems under one record has a golden record, before and after: the joiner made sure of that for the
merged ones.

### Conflicts open, against the holdout

| | Nora | Sam |
|---|---|---|
| Firms whose systems disagree, before and after | 20 to 4 | 20 to 4 |
| What they owe, before and after | USD 282,000.00 to USD 59,000.00 | not shown |
| Worked by the reconciler, now agreeing | 100%, of 16 | 100%, of 16 |
| Left alone, now agreeing | 0%, of 4 | 0%, of 4 |
| The agent's effect | **+100 points** | **+100 points** |
| After the week, with billing's correction by hand | 3 | 3 |

Read: `flags {"type":"GoldenCustomer","counts":true}`, and `value {"measure":"GoldenCustomer.agreeing_share","agent":"reconciler"}`,
parts `worked`, `held_out` and `effect`. Every write went to the system the key says was wrong: sales' address to
billing, unless mail to it bounced, and then billing's to sales.

The effect is 100 points because the made-up systems never fix a conflict on their own within the run. The week shows
what a real firm's holdout would: billing corrected one of the four left alone by hand, and the next sync closed it, so
Home then showed 25% of those left alone agreeing, and the effect at +75 points. Over a longer run, that's what the
holdout measures the agent against.

### The board, as the systems change

| | Nora, after | Nora, after the week | Sam, after | Sam, after the week |
|---|---|---|---|---|
| Golden records | 90 | 91 | 82 | 83 |
| Direct, Channel, Reseller | 45, 30, 15 | 41, 35, 15 | 40, 28, 14 | 41, 28, 14 |
| What they owe: Direct | USD 759,600 | USD 690,275 | withheld | withheld |
| Channel | USD 505,800 | USD 461,350 | withheld | withheld |
| Reseller | USD 276,700 | USD 223,900 | withheld | withheld |
| Customers with one golden record | 81.90% | 82.24% | 80.41% | 80.81% |

Read: `GET /api/dashboards/1`, each chart's `result`. Each figure is the same as `answers.py` gives from the two
systems' rows at that moment, for each reader. Nobody touched the board between the two reads: the week's payments, the
5 firms that moved to Channel in sales and the new firm all show after one sync. Sam sees the board as shared by Nora,
with every chart read at his clearance: counted without the public sector, and the chart of what they owe withheld,
since balances are above him.

### The time a person spends

Nobody typed an address or a number into either system. Nora made 13 decisions on possible duplicates, each with the
two records side by side, and approved 26 writes in 3 batches (`decided {"agent":"reconciler"}` and `decided
{"agent":"joiner"}`, `filters.person`). Before, each of those 26 was a person finding the firm in the other system,
deciding which address was right, and retyping it, and the 13 pairs were whatever someone noticed. A scripted run can't
measure minutes, so we don't give any: what it measures is 16 decisions where there were 39 records to find, compare and
edit by hand.

### What the agents cost

The reconciler spent EUR 1.13 and the joiner EUR 0.38 of their EUR 20 caps, priced at EUR 3 a million tokens in and EUR
15 out (`GET /api/agents/reconciler` and `/joiner`, `spend`). The stand-in counts the tokens a hosted model would have
been sent, so this is roughly what one at that price would cost, not what one did.

## Seeing it

Sign in as Nora, then as Sam in a private window:

- **Decisions** shows the conflicts routed to Revenue operations, and in Decided, the merges, the rejections and the
  approved writes, each with what was written where.
- **A golden record** shows each value with the system and row it came from: the name from a sales account, the balance
  from a billing customer.
- **Analyse, Customer master data** shows golden records by segment, what they owe, coverage, open signals and what
  waits. Sam sees it at his clearance.
- **Home** shows the reconciler's two groups and its effect, each figure a link to its records.
- **Build, Agents,** as Lena, shows each agent's limits, holdout, spend and record.

## What it doesn't show

- A model's judgement: the stand-in proposes by rule, sales' address unless mail to it bounced.
- A person's judgement on duplicates: the review here is a rule on the country. A person would read more of the two
  records, which Decisions shows them.
- Real Salesforce or Stripe: the connectors are the same, but the servers are local stand-ins, with no API limits,
  outages or real data's mess. Those runs wait for the end of the build.
- A public-sector firm in conflict: the guard won't write a raised record's fields to a system cleared for less, so the
  model would need that firm's fix to go another way, such as to a person.
- Real time: the week is one seed step, and conflicts don't fix themselves in the meantime.
