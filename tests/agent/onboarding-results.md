# Onboarding with a real model

Run with `tests/agent/onboarding.py`, on [samples/unseen](../../samples/unseen/README.md): 160 tables with cryptic, partly
German names, no declared keys or links, a backup, an archive and many leftovers, and bank accounts, emails and salaries in
among them. The goal was the one in its README, about overdue money and open orders. The model was Claude Haiku, standing in
for an endpoint through `tests/fakes/model.py --relay`, so Sepia called it the way it would call any OpenAI-compatible
endpoint. It saw only the requests, never `answers.sql`. The endpoint was cleared for the highest level, so it saw values,
except in the six columns that looked sensitive.

## The draft against the answer key

| What a good model has to get right | By hand | First run | Second run |
|---|---|---|---|
| Which tables | `kd_st`, `auf_k`, `rg_k` | Those three | Those three |
| Traps left out | backup, archive, temp copy, logs, staff | All left out | All left out |
| Overdue now, EUR | 518 invoices, 13,125,360.72 | 592 in all | 518 and 74, both amounts exact |
| Overdue now, CHF | 74 invoices, 1,863,067.62 | | |
| Open orders | 554 | Wrong: it guessed status 30 meant open | 554 |
| Cancelled invoices | never owed | Left out with `where` | Kept, marked, never overdue |
| Amounts | cents, two currencies | Divided by 100, kept apart | The same |
| Orders whose customer is gone | 11 | Loaded with no customer, and said so | The same |
| Sensitive columns | | IBAN and VAT left out, email behind `finance` | The same |

Each run took 8 turns, and sent about 630 KB to the model. The first run's wrong guess was the first thing it listed for the
reviewer to check, with the reason: "code 30 covers about three quarters of the orders, so the open list depends on this".
Before the second run, `compare_code` was added, and the agent used it to see that codes 10 and 90 have no invoices or
shipments and 20 and 30 do. It still had to infer that 20 is part-shipped and still open.

## The review

The reviewer approved every part, then asked for one change: "Leave the contact email out." The agent got its saved draft
back with the note, changed only `Customer`, tried it, and finished in 7 more turns. The review then showed `Customer` as
changed since approval and the other three parts still approved. After `Customer` was approved, publishing wrote the model
with nothing raised, and a normal sync loaded 480 customers, 3,000 orders and 2,364 invoices, with nothing in quarantine.

## The copilot, on the model the agent wrote

A person cleared for everything asked three questions, with Haiku again behind the copilot.

| Question | Answer | By hand | Turns |
|---|---|---|---|
| How much money is overdue right now, in each currency, and how many invoices is that? | 13,125,360.72 EUR across 518, 1,863,067.62 CHF across 74 | The same | 4 |
| Which customer owes us the most that's overdue in euros, and how much is it? | Hansa Antrieb AG, 177,991.33 EUR | The same | 2 |
| How many orders do we still have open? | 554 | 554 | 3 |

Every number came back with the tool, arguments and path it was read from, and no citation was refused. Each answer added
that some records might be out of the person's reach, though nothing was.

## What the model's feedback changed

- **A missed link.** Orders pointing at customers who are gone made the order column hold more values than the customer key,
  and a shortcut skipped it. The hint now comes from the overlap alone.
- **Codes.** It had no way to tell what a status meant, so it guessed. `compare_code` shows which codes have matching rows
  elsewhere.
- **True or false.** A boolean function always "had a value", so the trial now says how often it's true.
- **Small things.** `list_tables` says it lists 60 at a time, the agent is pointed at the validity rules before its first save,
  and `replace_in_draft` says that an error between two linked changes can just mean the second hasn't been made yet.
- **The relay.** A `next` that had given up could swallow the following request. That was the test harness, not Sepia, and a
  request is now only taken when it's answered.

## What this doesn't show

- It's one model, and it was cleared for values. A model that isn't sees no codes, so it can only guess what a status means and
  say so. That hasn't been tried with a real model.
- I made the source up, knowing what a model would need from it. A real ERP is messier, and far bigger than 160 tables.
- The trial load doesn't check set functions, so `overdue_total` was only checked by the copilot's answer.
- The model knew it was being tested, and it went through the relay, not a hosted endpoint over the network.
