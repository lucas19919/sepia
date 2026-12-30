# Order to cash: chasing overdue invoices, measured against a holdout

A firm with an order system full of overdue invoices wants three things: each one owned by someone, a reminder going to
every customer who owes, without a person writing them, and proof that the reminders get the money in sooner. This
chapter runs that on the unseen sample, from a fresh install, and says what Sepia measured.

Every number here comes from one run of [samples/unseen/SHOWCASE.md](../../samples/unseen/SHOWCASE.md) on 30 November
2026. Each says the read it came from, which
gives it again on that install, and each was checked against `samples/unseen/answers.sql`, worked out from the order
system itself.

**What's real and what isn't.** The data is synthetic: the unseen sample's seed made it up. The agent's model is a
stand-in that proposes a reminder on every invoice it's given, so this measures Sepia's loop, not a model's judgement.
The customers are made up too, and so is how they answer a reminder: the effect below is one we put in. And time was
moved, not waited for: the customers' payments over 90 days were written at once, dated ahead. What the run shows is
that Sepia runs the whole loop within its limits, and measures what the reminders did against invoices it left alone,
at each reader's clearance, the same as the source has it.

## The problem

The order system says what's owed and when it was due, in cents, with cryptic names, status codes and part payments
(see [the sample](../../samples/unseen/README.md)). Before Sepia, at a finance senior's clearance:

| | Ida, finance senior | Tom, finance clerk | Read |
|---|---|---|---|
| Overdue invoices | 592 | 555 | `flags {"type":"Invoice","counts":true}` |
| At stake on them | EUR 13,125,360.72 and CHF 1,863,067.62 | EUR 12,301,515.40 and CHF 1,665,716.83 | the same, the overdue rule's `value` |
| Ever reminded by the order system | 454 of 592 | 424 of 555 | `query {"type":"Invoice","filter":"is_overdue && dunning_level > 0"}` |
| Days to get paid, the year before Sepia | 37.4, over 1,343 invoices | 36.9, over 1,258 | `value {"measure":"Invoice.days_to_get_paid"}`, `baseline.before` |

Tom's numbers are lower because key accounts, and everything billed to them, are confidential, and he's cleared for
internal. He neither sees them nor counts them, anywhere in this chapter.

The order system records how many reminders an invoice has had, not when, so nobody could say which customers had been
chased lately. The overdue invoices are old: most were issued months before Sepia first read them.

## How Sepia works on it

- **The model** (`samples/unseen/model`) says an invoice is overdue when it's past due, not cancelled and not paid in
  full, raises a signal for each, and says what's at stake on it: `value: "outstanding"`. Its one action,
  `send_reminder`, emails the customer, with every value taken from the invoice. It goes without a person under 5,000,
  and with one person's approval above. The customer's address is confidential to finance: the reminder sends it to
  the mail server, and nobody who sends a reminder reads it.
- **Who handles what,** in Settings: each overdue invoice's work goes to the Receivables team, Ida and Tom, due in 14 days.
- **An agent,** `chaser`, handles the overdue signals. Its limits are settings, not model: at most 25 actions a day
  without a person, at most EUR 40 a month on its model, and a holdout of 20%, chosen at random, which it leaves alone,
  so its effect can be told from what would have happened anyway. Its holdout is measured by days to get paid.
- **Approvals:** what the agent proposes above its limits waits in Decisions, and alike ones come as a batch of up to
  100, with their totals and three to check in full.
- **The outbox** sends each approved reminder once, and records what became of it.
- **Value:** for the invoices the agent worked and those it left, days to get paid, what's still overdue and what's at
  stake, each with the invoices it's worked out over, at the reader's clearance.
- **A board,** Order to cash, made by Ida and shared with Tom, who reads it at his own clearance.

## What we did

One command from a fresh install (`docker compose -f compose.yaml -f samples/unseen/showcase/compose.yaml run --rm
showcase`), which took 7 minutes on this PC:

1. Set up the people, the team, routing, the agent's model and the agent, through Sepia's API as Lena, who runs
   Sepia.
2. Ran the agent until its list was done: 50 rounds, 145 seconds. It met all 592 overdue invoices, worked 488 and left
   104 alone.
3. Ida approved what waited for her: 461 reminders, in 5 batches.
4. The outbox sent 486 reminders to a local mail server that keeps them. None left the machine.
5. Moved time on 90 days: the sample's customers paid 424 of the 486 reminded invoices, and 50 of the 106 that weren't.
6. Synced, and read the measures as Ida and as Tom.

## What we measured

### Days to get paid, against the holdout

| | Ida | Tom |
|---|---|---|
| Worked by the agent | 275.4 days, 488 invoices | 278.9 days, 462 invoices |
| Left alone | 312.0 days, 104 invoices | 314.8 days, 93 invoices |
| The agent's effect | **−36.6 days** | **−35.9 days** |

Read: `value {"measure":"Invoice.days_to_get_paid","agent":"chaser"}`, parts `worked`, `held_out` and `effect`. Each
group opens on Home as the invoices it's worked out over. `answers.sql` query 6 gives the same counts and days from the
order system, for each reader.

Days to get paid is from an invoice's date to the day it was paid in full, over the invoices paid. These invoices were
already months old, so the days are far above the 37-day baseline, which is over invoices paid in the normal course.
The groups are comparable with each other, not with the baseline. Which old invoices fall in which group is chance, and
moves the difference too: in an earlier run where Sepia refused every reminder (the stand-in wrote a number it hadn't
read, and Sepia's grounding check stopped it), the two groups still differed by 14.5 days with no reminder sent at all.
So a single run's effect carries about that much noise.

### Money and risk

| | Ida | Tom |
|---|---|---|
| Worked: at stake as the reminders went | EUR 10,665,665.07 and CHF 1,576,436.55 | EUR 10,042,788.50 and CHF 1,438,090.91 |
| Worked: at stake 90 days on | EUR 1,150,497.03 and CHF 388,982.79 | EUR 1,063,120.50 and CHF 364,792.16 |
| Worked: still overdue | 63 of 488 | 57 of 462 |
| Left alone: at stake as the reminders went | EUR 2,459,695.65 and CHF 286,631.07 | EUR 2,258,726.90 and CHF 227,625.92 |
| Left alone: at stake 90 days on | EUR 1,413,421.78 and CHF 113,335.28 | EUR 1,345,422.32 and CHF 89,734.38 |
| Left alone: still overdue | 55 of 104 | 51 of 93 |
| All overdue invoices, before and after | 592 to 118 | 555 to 108 |

Read: `value` with the measure above, `at_stake` in each part, read before and after the payments;
`value {"measure":"Invoice.overdue_count","agent":"chaser"}`; and `flags {"type":"Invoice","counts":true}`.

So 87% of the invoices the agent worked were paid within the 90 days, against 47% of those it left, and the euros at
stake on its group fell by 89%, against 43%. Those gaps are the customers' made-up behaviour coming back through
Sepia's measures, as it should.

### Coverage

The order system's dunning had reached 454 of 592 overdue invoices at some time, with no date. In this run, a reminder
went for 486 of them, 82%, each recorded with when it went (`reminded_at`), and the 104 left alone are the holdout,
which is how many weren't reminded on purpose. Two the agent worked got none: Sepia refused them, because their order
points at a customer who isn't in the order system, so there's nobody to send it to.

### The time a person spends

Nobody wrote a reminder: each one's text came from its invoice. Of the 486, 25 went without a person, which used the
agent's 25 for the day, and Ida approved 461 in 5 batches (`decided {"agent":"chaser"}`, `filters.person`). Before,
each of those was a reminder someone in finance wrote and sent. A scripted run can't measure minutes, so we don't give
any: what it measures is 5 approvals where there were 486 reminders to write.

### What the agent cost

EUR 22.71 of its EUR 40 cap, priced at EUR 3 a million tokens in and EUR 15 out, for 592 pieces of work (`GET
/api/agents/chaser`, `spend`). The stand-in counts the tokens a hosted model would have been sent, about four
characters to a token, so this is roughly what a hosted model at that price would cost, not what one did.

## Seeing it

Sign in as Ida, then as Tom in a private window:

- **Home** shows the agent's two groups, its effect and the baseline, each figure a link to its invoices. Tom's are
  counted without key accounts.
- **Analyse, Order to cash** shows what's overdue, by currency, days to get paid by segment, open signals and what
  waits. Ida's has a key accounts bar; Tom's doesn't, and he sees the board as shared by Ida.
- **Build, Agents, chaser,** as Lena, shows its limits, its spend against its cap and its record: 486 decisions, 461
  approved by a person, and a suggestion to let it send alone up to what was approved.

## What it doesn't show

- A model's judgement: the stand-in proposes the reminder every time.
- Real customers: how much reminders help is whatever it is for a firm, and this run measures it rather than assumes it.
- Real time: the payments are dated up to 90 days ahead, so Home's "since Sepia" counts only payments up to today,
  which are the sample's own, not the made-up ones. The groups count every payment.
- A real mail server: the reminders went to a local one that keeps them.
