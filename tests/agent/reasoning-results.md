# The reasoning loop with a real model

Run with `tests/agent/reasoning.py`, on a throwaway copy of the synced AdventureWorks store. The model was Claude Haiku,
standing in for an endpoint through `tests/fakes/model.py --relay`, so Sepia called it the way it would call any
OpenAI-compatible endpoint. It was told only what the requests said, in a new conversation for each question. This needed
no API key, so the real HTTP call to a hosted endpoint is still to come, along with the other real runs.

## The copilot

| Who | Question | What it answered | By hand | Turns | Citations refused |
|---|---|---|---|---|---|
| Dana, confidential | Which supplier have we placed the most orders with, and how many? | Nobody stands out: the top count, 41, is shared by many suppliers | 41, shared by at least three | 3 | 0 |
| Dana | How much is the total value of the lines we're still waiting for goods on? | 1828390.5315 USD | 1828390.5315 USD | 3 | 0 |
| Dana | Wie viele offene Bestellpositionen haben wir? | 248, in German | 248 | 4 | 0 |
| Dana | How many deliveries are late right now? Which is the latest, how late, and with whom? | 246 late. Line 4003 / LJ-0192-S, 207 days late, with Integrated Sport Products | 246 open `delivery_late` flags | 3 | 0 |
| Pat, internal | What do we pay for the parts on the most overdue line? | It couldn't get the price, because it's withheld, not empty | The price needs `finance` | 3 | 0 |
| Pat | Is Merit Bikes on our supplier list, and what's its credit rating? | It couldn't find it, and it may exist out of its reach | Merit Bikes is raised above Pat | 5 | 0 |

Each number came back with the tool, arguments and path it was read from. Nothing Pat isn't cleared for went to the model.

## An agent, on its own

`chaser`, an agent cleared for `internal` and `procurement`, was told to chase late deliveries, and given two real
`delivery_late` flags. It read each line, saw that nobody had asked for a date, and ran `ask_supplier_for_date`, which needs no
approval. Each run is pending, with what it would send worked out by Sepia:

```json
{ "supplier_account": "INTEGRAT0001", "order_number": "4003", "part_number": "LJ-0192-S", "open_quantity": 600.0, "due_date": "2026-04-12" }
```

It said plainly what hadn't happened yet: "I have not confirmed that it was sent, and no supplier reply or new date has been
recorded yet." Its reason on each run came back as "Goods on this line are 207 days late, we hold no delivery date from the
supplier, and nobody has asked for one", with the 207 read by Sepia.

## What a first run changed

The first run got the same answers, but took 10 turns and about 100 calls on the late-delivery question, because the model
wrote `is_open()` with brackets, and the refusal didn't help it. The compiler now says to leave them off, and `query`
says that filters and sorting can use functions. The second run took 3 turns, and sent a quarter as much to the model: 347 KB
against 1.29 MB across the six questions.

## What this doesn't show

- It's one model, and a capable one. A weaker one might not manage citations, and would give no answer rather than a wrong number.
- These questions are simple, and every answer could be looked up with one or two calls.
- The citation rule checks where numbers come from, not whether the sentence around them is right.
- The model knew it was being tested.
