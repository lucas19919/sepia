# The shakedown

Sepia on this machine against local stand-ins for the systems it talks to, so mail, Stripe and sign-in can be tried
with no account or key. The stack is `deploy/shakedown/compose.yaml`, run as the Docker project
`sepia-shakedown`:

| What | Stand-in | Where, on 127.0.0.1 |
|---|---|---|
| Mail | Stalwart 0.11, the server deploy/prod runs, with the domain `shakedown.example.com` | SMTP 55461, IMAP 55462, JMAP 55463 |
| Billing | `stripe/stripe-mock`, Stripe's own stand-in, which takes any test key | 55464 |
| Sign-in | Dex, an OpenID Connect provider, with one person and a client for Sepia | 55465, at `/dex` |
| The store | Postgres with pgvector | 55460 |
| Sepia | built from this checkout and run here, with the outbox beside it | 55466 |

Two mailboxes are made: the firm's, `hello@shakedown.example.com`, and a customer's,
`customer@shakedown.example.com`. Dex's person is `ada@shakedown.example.com`. Every password and secret is made at random
the first time in `data/shakedown/values.env` (git ignores it), and the scripts never print one: read them there.
Nothing leaves the machine. example.com is kept for examples and never gets mail.

It needs Docker, cargo, Node with the app's packages, and Python with the connectors' packages
(`py -3 -m pip install -r connectors/requirements.txt`). The first start builds the engine, the worker and the app.

## Proving it works

```bash
sh deploy/shakedown/check.sh
```

It starts from nothing, runs every path below against a new empty workspace, and takes it all down again, in four or
five minutes once Sepia is built. Each step prints `ok` and what it proved, or stops at `FAILED` with why.
`SHAKEDOWN_KEEP=1` leaves the stack up afterwards. Sepia's log and the outbox's are in `data/shakedown/`.

## Trying it by hand

```bash
sh deploy/shakedown/up.sh
```

starts the stack and Sepia, and says where it is: http://127.0.0.1:55466. Ctrl-C stops Sepia, and the stack stays up
until `sh deploy/shakedown/down.sh`, which forgets every mailbox, record and setting, so the next start is from nothing.

1. **The first admin.** Open http://127.0.0.1:55466, where the first-run setup asks for a one-time code. It's in
   `data/shakedown/engine.log`, the four groups of four after "make the first admin". Make yourself the admin, then
   skip to Sepia or go through the setup.
2. **Apps.** In Build's Apps, install CRM, then Subscriptions and Email.

### Stripe

Subscriptions' billing system reads stripe-mock: `up.sh` gives Sepia its address and a made-up test key as
`SEPIA_SOURCE_BILLING_DSN`, as any source's login may come. Sync in Build's Data.

**Working:** the sync finishes with 3 rows, and Subscriptions shows one customer, one invoice and one subscription,
which are stripe-mock's fixed examples (it keeps nothing it's sent).

**With your own Stripe test key:** stop Sepia and start it with `SHAKEDOWN_STRIPE=real sh deploy/shakedown/up.sh`, so
the stand-in's login isn't set. In Build's Connect, the Stripe tile takes the test key, which is sealed and never shown
again. Only a key starting `sk_test_` or `rk_test_` is taken. Then sync. Working: the customers, invoices and
subscriptions of your test account.

### Mail

In Settings, Channels, open Mailbox and give:

- Address: `hello@shakedown.example.com`
- Password: `SHAKEDOWN_FIRM_PASSWORD` from the values file
- Mail server: `127.0.0.1:55463`

**Working:** the sheet says `127.0.0.1, over JMAP`, and the login is sealed.

Then write to the firm as the customer, and read the customer's inbox:

```bash
py -3 deploy/shakedown/shakedown.py mail "Where is my order?"
py -3 deploy/shakedown/shakedown.py inbox
```

**Working:** within a minute, Email's Threads has the customer's thread, waiting on us. Reply from the thread and
send it. It waits its two minutes, in which Stop sends nothing, then the outbox sends it, and `inbox` lists
`Re: Where is my order?`. The thread is then waiting on them.

Any mail app can sign in too, with the address and its password: IMAP on 127.0.0.1:55462 and SMTP on 127.0.0.1:55461,
both without TLS, which is only for this machine.

### Sign-in with Dex

1. In Settings, Access, open Other sign-in and give:
   - Issuer address: `http://127.0.0.1:55465/dex`
   - Client ID: `sepia-shakedown`
   - Client secret: `SHAKEDOWN_DEX_SECRET` from the values file
2. In Access, add a person, `ada`, give her a role (add one under Roles first if there's none), and her ID at the
   provider: `ada@shakedown.example.com`.
3. Sign out. The sign-in screen offers "Sign in with your company account". Dex asks for
   `ada@shakedown.example.com` and `SHAKEDOWN_DEX_PASSWORD` from the values file.

**Working:** you're back in Sepia as ada, with her role's spaces on the rail. Signing in as a Dex person nobody linked
is refused, and says to ask a manager.

### A hosted model: OpenCode Go

Nothing in the stack stands in for a model. To try OpenCode Go, once the stack is up:

1. In Build's Agents, under Models, open Any other API and give:
   - Address: `https://opencode.ai/zen/go/v1`. If Sepia shows no list of its models, use
     `https://opencode.ai/inference/go/v1`.
   - Key: your OpenCode Go key, pasted once. It's sealed with `SEPIA_SECRETS_KEY` from the values file and never shown
     again.
2. Choose a model from the list Sepia shows that does tool calls: Sepia's copilot and agents call `chat/completions`
   with tools (`crates/gateway/src/lib.rs`).
3. **It may see:** the lowest level, `public`, and no compartments.

The first model added answers the copilot. **Working:** Sepia lists the models with the key, and the copilot answers a
question, citing the read each number came from. It's only ever sent what's public: CRM's and Email's records are
internal, so it has little to go on until it's cleared for more, which is the guard doing its job.

The key can come from the environment instead: set `SEPIA_KEY_OPENCODE` before `up.sh`, then add the endpoint with
the engine, where `SEPIA_STORE` is the store's address with `SHAKEDOWN_STORE_PASSWORD`, as `shakedown.py` writes it:

```bash
target/debug/sepia-engine ai add data/shakedown/model opencode --url https://opencode.ai/zen/go/v1 --model MODEL --runs external --highest-level public --key-env SEPIA_KEY_OPENCODE
target/debug/sepia-engine ai assign data/shakedown/model copilot opencode
target/debug/sepia-engine ai test data/shakedown/model opencode
```

## What's loosened, and what isn't

Sepia runs with `SEPIA_ALLOW_LOCAL_SERVICES=1`, the switch that lets its connectors reach a server on this machine,
which is off unless set and refused in production. Nothing else is changed: Stripe's connector still takes only a test
key, and plain http only to this machine; the mail connectors take a server without TLS only on this machine; sign-in
takes an issuer over plain http only on this machine. Every port is published on 127.0.0.1 alone.

## Rough edges found

- Stalwart 0.11 refuses every JMAP submission with `forbiddenMailFrom` while its `session.auth.must-match-sender` is
  on, as it is unless set, even from the account's own address and identity; SMTP with the same login sends. The
  stack's `stalwart.toml` turns it off, and a submission whose sender isn't its identity's address is still refused
  (`forbiddenFrom`). A firm's own Stalwart, and the one deploy/prod runs for a firm, will need the same.
- Sepia sends over JMAP only as an identity of its `from` address. Stalwart makes a mailbox's identity the first time
  it's asked for them, but not under `.test`, which it won't take as an address, so the domain is under example.com.
  Settings' Mailbox sheet doesn't check the account has one yet.
- Stalwart tries to fetch its spam filter's rules from GitHub as it starts, and only logs that it couldn't.
- deploy/prod named Stalwart's image `stalwartlabs/stalwart:v0.11`, which doesn't exist: 0.11 is
  `stalwartlabs/mail-server:v0.11`, which keeps its config and data under `/opt/stalwart-mail`. Both are fixed there,
  as here, but its mail profile hasn't been run.
