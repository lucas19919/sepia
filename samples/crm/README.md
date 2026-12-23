# Customers across sales and billing

The master data showcase runs on this sample, from a fresh install to its measured result, with one command:
[SHOWCASE.md](SHOWCASE.md). Its story is a step of its own, `story`, with its answer key in [answers.py](answers.py), and
it's written up in [docs/use-cases/master-data.md](../../docs/use-cases/master-data.md). What follows is the smaller story
the worker's tests tell.

One customer in Salesforce and Stripe becomes one record, and unsure matches go to quarantine. `seed.py` tells
a story in three steps, with a sync after each:

| Firm | In | What should happen |
|---|---|---|
| Acme | Both, matching on number and email | One record. Sales' name and phone win, and billing gives the balance |
| Bolt | Both, matching on email | One record. Billing fills what sales doesn't hold. Later its emails disagree, so it keeps its last good values |
| Cog | Both, same number but different emails | Nothing's sure, so both rows and its invoice wait in quarantine. Later the email's fixed, and it becomes one record |
| Dune | Billing only | Its own record. Later it turns out to be Evergreen, so the two fold into one |
| Evergreen | Sales only | Its own record |
| Fern | Both | One record. It loses its sales row and keeps what sales gave it, then loses its billing row and is marked missing |
| Gale | Sales, and two billing customers | A chain of matches, so all three are one record |
| Hale | Sales, and two billing customers | A chain that holds two account numbers, so all three wait in quarantine |

A fourth step, `near`, adds near matches, which the sync keeps apart and Sepia suggests in Decisions:

| Firm | In | What should happen |
|---|---|---|
| Nordkamm | Both, the account number written `NW-4410` and `nw 4410`, with different emails | Two records, suggested as a possible duplicate since they share an account number |
| Halvorsen | Both, billing misspelling the name and holding no email | Two records, suggested since their names are alike |
| Kestrel | Kestrel Marine in sales, Kestrel Mining in billing | Not suggested: their emails say they're two firms |

`crates/worker/tests/merge.rs` checks all of this against local servers shaped like the two APIs, and that a merge a
person confirms, a rejected suggestion and an undone merge all last through the next sync.

## The golden record, joined from both

`GoldenCustomer` is one row joined from sales and billing on the account number both hold (`bindings.yaml`, with
`sources: [crm, billing]`). Its name, segment and country come from sales, and its billing email and balance from
billing, and each value says which system and row it came from. It's for the firms both systems hold under one
number, and it leads to the `Customer` merged from the same rows:

| Firm | What should happen |
|---|---|
| Acme, Cog, Fern, Gale, Hale | A golden record each after the first step, since sales and one billing customer share the number. Acme's is in the direct segment, with a balance of 1,250 USD |
| Fern | Missing after the second step, once sales deletes it |
| Evergreen | A golden record after the second step, once billing's Dune takes its number |
| Acme | Moves to the channel segment in the `segment` step. While billing can't be read, the join doesn't run, so it keeps its last values until both are read again |

It has no `identity`, so it never folds into a customer or shows as a possible duplicate. `crates/worker/tests/joined.rs`
checks this.

## A flag, a proposal, an approval and a write

When a customer says it won't pay, billing notes that on the invoice, and the next sync raises the
`disputed_and_open` flag. An agent reads it, and proposes `write_off`. A person approves, and the outbox worker
tells Stripe the invoice is uncollectible. `crates/worker/tests/outbox.rs` runs this against a local server, including
every way the call can go wrong.

To run it against Stripe's test mode, you only need a test key. It makes two customers with a disputed invoice each
in your test account, and needs no Salesforce:

```bash
export SEPIA_SOURCE_BILLING_DSN=sk_test_...
SEPIA_PYTHON="py -3" cargo test -p sepia-worker --test outbox -- --ignored --nocapture
```

Stripe won't delete a finalised invoice, so those stay in the test account. Each run makes its own.

## Writing back

Besides marking an invoice uncollectible, the model fixes what the two systems disagree on, each fix an action that
waits for a person's approval and goes through the outbox: `use_sales_email` writes sales' address to the billing
customer, `use_billing_email` writes billing's to the sales contact, and `copy_account_number_to_billing` gives billing
sales' account number, so the two rows join into a golden record. `connectors/crm.yaml` is sales' profile, with the one
write it takes. The model releases to each system only the fields its write needs, from records it otherwise keeps at
internal, and never a public-sector firm's, which it raises to confidential.

## Running it for real

You need a Stripe account in test mode and a free Salesforce Developer Edition org. Start from an empty Stripe
test account, because Stripe won't delete a finalised invoice.

**Stripe:** copy the test secret key from the [API keys page](https://dashboard.stripe.com/test/apikeys). It starts
`sk_test_`, and the connector refuses anything else.

**Salesforce:** the quickest login is an access token from the [Salesforce CLI](https://developer.salesforce.com/tools/salesforcecli):

```bash
sf org login web
sf org display --verbose
```

That prints the org's address and an access token, which lasts a few hours. Set both logins in your shell, so
they never go in a file:

```bash
export SEPIA_SOURCE_BILLING_DSN=sk_test_...
export SEPIA_SOURCE_CRM_DSN="https://your-org.my.salesforce.com?access_token=..."
```

For something that lasts, set up an external client app with the client credentials flow, and use
`?client_id=...&client_secret=...` instead. Then run each step, and look at the numbers after each sync:

```bash
docker compose -f deploy/docker-compose.yml up -d --wait
py -3 samples/crm/seed.py first
cargo run -p sepia-worker -- sync samples/crm --store "host=127.0.0.1 port=55440 user=sepia password=sepia-dev dbname=sepia_crm" --python "py -3"
py -3 samples/crm/seed.py second
cargo run -p sepia-worker -- sync samples/crm --store "host=127.0.0.1 port=55440 user=sepia password=sepia-dev dbname=sepia_crm" --python "py -3"
```

The database `sepia_crm` has to exist first, and it keeps this sample apart from AdventureWorks:

```bash
docker exec sepia-core-store-1 psql -U sepia -d postgres -c "CREATE DATABASE sepia_crm"
```

A developer org comes with sample accounts and contacts. They become records too, which is fine: only the seeded
firms have a second source.
