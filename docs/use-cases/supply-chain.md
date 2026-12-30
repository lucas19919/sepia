# Supply chain: ordering within a budget, and chasing late suppliers by email

A bicycle maker's purchasing team wants three things: every part that runs low ordered, from the right supplier, without
a person typing the order unless it's a big one; every late delivery chased, and the supplier's answer where the team
works, not in someone's inbox; and to know which late deliveries put production at risk. This chapter runs that on
AdventureWorks, from a fresh install, and says what Sepia measured.

Every number here comes from one run of [samples/adventureworks/SHOWCASE.md](../../samples/adventureworks/SHOWCASE.md)
on 5 December 2026. Each says the read it came
from, which gives it again on that install, and each was checked against `samples/adventureworks/answers.sql`, worked
out from the ERP itself.

**What's real and what isn't.** The data is AdventureWorks', Microsoft's sample of a bicycle maker, with stock added,
since the dump has none, and an order desk address made for each supplier. The agents' model is a stand-in that does the
same with every piece of work, so this measures Sepia's loop, not a model's judgement. The suppliers' answers are made
up: which suppliers answer, and the dates they give. And time was moved, not waited for: every reply went in at once, as
if each supplier had answered within the week. What the run shows is that Sepia orders within its limits, sends each
request for a date by email through its outbox, reads each reply back onto the line it answers, and measures what
chasing did against lines it left alone, at each reader's clearance, the same as the source has it.

## The problem

The ERP has the parts with their reorder points, the suppliers and their terms, the purchase orders and their lines, and
the work orders that need parts. It doesn't say what's short once what's on its way is counted, which late lines matter
to production, or when a late delivery will come. Before Sepia, at the purchasing lead's clearance:

| | Marta, purchasing lead | Ben, buyer | Read |
|---|---|---|---|
| Parts below their reorder point, with what's on its way | 17 | 17 | `flags {"type":"Part","counts":true}` |
| What ordering what's short costs | USD 252,309.47 | not shown: prices are above him | the same, the rule's `value` |
| Late order lines | 247 | 243 | `flags {"type":"OrderLine","counts":true}` |
| On those lines | USD 1,828,063.37 | not shown | the same |
| Lines that put production at risk | 50 | 50 | the same, `threatens_production` |
| Late lines with a delivery date from their supplier | 0% | 0% | `metric {"name":"OrderLine.dated_share","filter":"is_late"}` |

Ben's counts are lower because suppliers with the lowest credit rating, and everything ordered from them, are
confidential, and he's cleared for internal. He neither sees them nor counts them, anywhere in this chapter. Prices are
confidential to finance, so he sees no money at all.

The ERP has a column for a supplier's promised date on each order line, and in AdventureWorks it's empty: nobody had
asked, or nobody wrote the answer down. Nor does it record that anyone asked.

## How Sepia works on it

- **The model** (`samples/adventureworks/ontology.yaml`) says a part needs ordering when its stock, plus what's on its
  way, is under its reorder point, raises a signal for each, and says what ordering what's short costs at the cheapest
  active supplier: `value: "reorder_cost"`. An order line is late when it's open and past its due date, and threatens
  production when open work orders need more of its part before it arrives than stock and sooner deliveries give.
- **Its actions:** `draft_purchase_order` makes an order from the supplier the model picks (preferred, then the shortest
  lead time, then the price), for what's short. It goes without a person up to 2,000 USD, and with one person's approval
  above, worked out on the full data when it's proposed and again when it's approved. `send_purchase_order` sends a
  draft to the suppliers' messaging system. `ask_supplier_for_date` emails the line's supplier, with every value taken
  from the line, so nobody writes any of it, and `record_supplier_date` puts the date a supplier gave on the line.
- **Mail,** in and out: a request goes through the outbox, once, to the mail server. The supplier's reply comes back
  over IMAP, matched by the message it answers, never by who sent it, and lands on the line it's about, as an outsider's
  words. A reply to an agent's request puts the line back on that agent's list.
- **Who handles what,** in Settings: parts to order and late lines go to the Purchasing team, Marta and Ben; lines that put
  production at risk go to Marta, due in 2 days.
- **Two agents.** `buyer` handles parts to order and drafts not yet sent. `chaser` handles late lines: it emails for a
  date, reads the reply on the line, and records the date. Their limits are settings, not model: at most 40 and 25
  actions a day without a person, and at most EUR 40 a month each on their model. The chaser leaves 20% of late lines
  alone, chosen at random, so what chasing does can be told from what would have happened anyway, measured by the share
  of lines with a date from their supplier (`OrderLine.dated_share`).
- **Approvals:** what an agent proposes above its limits waits in Decisions, and alike ones come as a batch of up to
  100, with their totals and three to check in full.
- **Value:** for the lines the chaser worked and those it left, the share with a supplier's date and what's on them,
  each with the lines it's worked out over, at the reader's clearance.
- **A board,** Supply chain, made by Marta and shared with Ben, who reads it at his own clearance.

## What we did

One command from a fresh install (`docker compose -f compose.yaml -f samples/adventureworks/showcase/compose.yaml run
--rm showcase`), which took 7 minutes on this PC, restoring AdventureWorks included:

1. Set up the people, the team, routing, the agents' model and the agents, through Sepia's API as Lena, who runs Sepia.
2. Ran the agents until their lists were done: 207 pieces of work in 19 rounds, 61 seconds. The buyer drafted an order
   for each of the 17 parts and sent the 3 under 2,000 USD. The chaser met all 247 late lines, worked 190 and left 57
   alone, and asked for a date on 25 alone, its limit for the day; the rest waited for Marta.
3. Marta approved what waited for her: 14 orders and 165 requests for a date, in 3 batches. The buyer sent the 14 orders
   she'd approved.
4. The outbox sent 17 orders to the suppliers' messaging system and 190 emails to a local mail server that keeps them.
   None left the machine.
5. The sample's suppliers answered: 55 of the 76 suppliers asked, with 137 replies, 127 of them with a date. The outbox
   read all 137 back onto the requests they answer, the chaser read each and proposed the date it gave, and Marta
   approved those 127 in 2 batches.
6. Synced, and read the measures as Marta and as Ben.

## What we measured

### Late lines with a supplier's date, against the holdout

| | Marta | Ben |
|---|---|---|
| Chased by the agent | 66.84%, of 190 lines | 67.74%, of 186 lines |
| Left alone | 0%, of 57 lines | 0%, of 57 lines |
| The agent's effect | **+66.84 points** | **+67.74 points** |
| All late lines with a supplier's date, before and after | 0% to 51.4% | 0% to 51.9% |

Read: `value {"measure":"OrderLine.dated_share","agent":"chaser"}`, parts `worked`, `held_out` and `effect`, and `metric
{"name":"OrderLine.dated_share","filter":"is_late"}`. Each group opens on Home as the lines it's worked out over.
`answers.sql` query 10 gives the same from the ERP and the suppliers' own rule, for each reader.

The lines left alone stay at 0%, because the sample's suppliers answer only when asked. That's the made-up part. At a
firm whose suppliers sometimes send a date unasked, the holdout would show it, and the effect would be smaller. Home
also shows a "before Sepia" figure of 2.1%: it's worked out over lines due in the year before Sepia's first read, by
their due date, and counts the dates the chaser recorded on them today, since the ERP had none. So it isn't a before;
the before is the 0% above.

### Production risk

| | Marta | Ben |
|---|---|---|
| Lines that put production at risk, before and after the suppliers answered | 50 to 46 | 50 to 46 |
| Late lines, before and after | 247 to 247 | 243 to 243 |

Read: `flags {"type":"OrderLine","counts":true}`. `answers.sql` query 9 gives both, before and after, from the ERP.

Four lines stopped threatening production because their suppliers' dates come before the work orders need the parts;
until then the model had assumed the latest of the due date, the supplier's lead time and the ship date. Every late line
is still late: the dates the suppliers gave are 3 to 30 days ahead, after the due dates that had passed. What changed is
that 127 of them now say when, and Marta's 46 lines at risk are the ones to expedite.

### Money

| | Marta |
|---|---|
| What ordering what's short costs, before | USD 252,309.47, for 17 parts |
| Ordered, without a person | 3 orders, USD 207.10 |
| Ordered, with Marta's approval | 14 orders, USD 261,234.37 |
| Parts below their reorder point, after | 0 |
| On the late lines | USD 1,828,063.37 |

Read: `flags {"type":"Part","counts":true}`, the rule's `value`; `query {"type":"PurchaseOrder","filter":"part !=
null"}`; and `answers.sql` query 8, which gives each order's supplier and quantity. Every order went to the supplier and
for the quantity the answer key gives. The orders come to more than the rule's value because they're for whole units and
from the preferred supplier, which isn't always the cheapest. Ben sees none of these figures: prices are confidential to
finance.

### Coverage

Before, no late line had a date from its supplier, and the ERP doesn't record whether anyone asked. In this run, the
chaser emailed about 190 of the 247 late lines, 77%, each recorded with when (`date_requested_at`) and the email on the
line's timeline; the 57 left alone are the holdout, which is how many weren't asked on purpose. Every part below its
reorder point was ordered, so none is left: `answers.sql` would leave a part for a person if no active supplier held
terms for it, and on AdventureWorks there's none.

### The time a person spends

Nobody wrote an email or typed an order: each one's words and numbers came from its record. Of the agents' 351 actions
(17 orders drafted and 17 sent, 190 emails, 127 dates recorded), Marta approved 306 in 5 batches, and 45 went without a
person: the buyer's 3 small orders and its 17 sends, and the chaser's 25 for the day (`decided {"agent":"buyer"}` and
`decided {"agent":"chaser"}`, `filters.person`). Before, each of those was a person's email, an order typed into the
ERP, or a reply read and copied across. A scripted run can't measure minutes, so we don't give any: what it measures is
5 batches of approvals where there were 334 emails, orders and dates to write or copy. A higher daily limit for the
chaser, a setting, would leave Marta fewer still.

### What the agents cost

The buyer spent EUR 2.26 and the chaser EUR 19.54 of their EUR 40 caps, priced at EUR 3 a million tokens in and EUR 15
out (`GET /api/agents/buyer` and `/chaser`, `spend`). The stand-in counts the tokens a hosted model would have been
sent, about four characters to a token, so this is roughly what a hosted model at that price would cost, not what one
did.

## Seeing it

Sign in as Marta, then as Ben in a private window:

- **Home** shows the chaser's two groups, its effect and the baseline, each figure a link to its lines. Ben's are
  counted without the suppliers on credit watch, and without money.
- **A late line's record** shows on its timeline the request that went, the supplier's reply word for word, the chaser's
  proposal of the date in it, Marta's approval, and the date on the line.
- **Analyse, Supply chain** shows lines that put production at risk, by supplier, the share of late lines with a date,
  parts to order, open signals and what waits. Ben sees it as shared by Marta, with every chart read at his clearance,
  except the share of late lines with a date: Marta typed its filter, so it's withheld from someone cleared for less,
  who can pin his own.
- **Build, Agents,** as Lena, shows each agent's limits, its spend against its cap and its record.

## What it doesn't show

- A model's judgement: the stand-in does the same with every piece of work, and finds the date in a reply with a
  pattern, not by reading it.
- Real suppliers: whether they answer, and how fast, is whatever it is for a firm. The holdout here shows 0% because the
  made-up suppliers never write unasked.
- Real time: every reply went in at once. A real chaser would wait days, and Sepia's limits on how often it asks would
  matter more.
- A real mail server or suppliers' system: both are local fakes that keep what they're sent.
- Slack: approvals here are in Decisions. Slack carries them the same way, and isn't part of this run.
