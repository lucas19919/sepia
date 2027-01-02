# Running Sepia

For whoever runs, secures, backs up or extends Sepia. How to use it is on https://getsepia.dev/docs, how the engine
works is in [the engine's README](../crates/engine/README.md), and the ontology language is in [its
specification](../crates/ontology/SPEC.md).

**Contents**

- **Run it:** [On your own machine, with Docker](#on-your-own-machine-with-docker), [Running it for a
  firm](#running-it-for-a-firm), [Backups and restore](#backups-and-restore), [Storage and mail on this
  server](#storage-and-mail-on-this-server)
- **Set it up:** [Settings, logins and keys](#settings-logins-and-keys), [Sign-in and the
  directory](#sign-in-and-the-directory), [From the command line](#from-the-command-line), [Onboarding: from a source to
  a model](#onboarding-from-a-source-to-a-model)
- **Data in:** [How a sync works](#how-a-sync-works), [Connectors](#connectors), [Imports and dropped
  files](#imports-and-dropped-files), [How rows become one record](#how-rows-become-one-record), [Apps](#apps)
- **Work out:** [How an action reaches another system](#how-an-action-reaches-another-system), [Mail](#mail),
  [Chat](#chat)
- **Other programs:** [BI tools over SQL](#bi-tools-over-sql), [The typed SDK](#the-typed-sdk), [Outside agents over
  MCP](#outside-agents-over-mcp)
- **Look after it:** [Checking the audit log](#checking-the-audit-log), [Erasing a person](#erasing-a-person),
  [Search](#search), [The store](#the-store)
- **Build it:** [Tests](#tests), [Limits](#limits)

`py -3` in the commands below is Python's launcher on Windows. Elsewhere, write `python3`.

## On your own machine, with Docker

On a machine with only Docker, from the repository's root:

```bash
docker compose up
```

`compose.yaml` downloads the latest release's image, for Intel, AMD and ARM machines, with Sepia and the models for
search and scans in it (`deploy/Dockerfile`). If there's none to download, it's built from the checkout. It starts
beside a store on http://localhost:8080, as an empty workspace. Sepia's log prints a one-time code, such as
`ABCD-EFGH-JKLM-NPQR`, and `docker compose logs sepia` shows it again.

The first-run setup in the browser asks for that code and makes the first admin, cleared for everything. The code works
once, for an hour, and a new one is printed when it ends. After five wrong codes, tries wait 15 minutes. Once there's an
admin, no code works.

The setup then asks for an AI model, the firm's website, a system or files, and who else should be in it. All of it
can wait, and is in Settings and Build afterwards. Sepia starts without an AI model, but drafting a model of your
systems, the copilot and the agents wait until one is added.

### What can be set

Set these before `docker compose up`:

| Variable | What it does |
|---|---|
| `SEPIA_SAMPLE` | Starts with a sample instead: `unseen` (an order system with overdue invoices) or `maritime` (vessels and sanctions lists). The first time, it seeds the sample's own database and syncs it |
| `SEPIA_PORT` | The port on this machine, 8080 unless it's set |
| `SEPIA_SECRETS_KEY` | 64 hex digits (`openssl rand -hex 32`) that seal the logins and keys pasted in the browser. Unset, `deploy/start.sh` makes a random one the first time and keeps it in the `data` volume. The image names that file in `SEPIA_SECRETS_KEY_FILE`, so a command run with `docker compose exec sepia` finds the key too |
| `SEPIA_STORE_PASSWORD`, `SEPIA_SAMPLE_PASSWORD` | The store's and the sample's passwords, only before the first start |
| `SEPIA_IMAGE` | The image to run, the latest release's unless it's set. `ghcr.io/lucas19919/sepia:0.1.0-quickstart` stays on one version |
| `SEPIA_KEY_GOOGLE_CLIENT_ID` and the like | Sepia's app at Google, Microsoft or Salesforce, for [signing in with them](#signing-in-with-google-microsoft-or-salesforce) |
| `SEPIA_BACKGROUND` | `off` runs only the server: nothing approved is sent to another system, and no agent starts by itself. The showcases set it, since their data is made up as they start |
| `SEPIA_BUILD_JOBS` | How many jobs the image's build runs at once. Unset means one per core, and each takes about 1.5 GB |

`unseen` sends its reminders to a mailbox of its own inside the container, so nothing leaves the machine. To send them
for real, set `SEPIA_SOURCE_MAIL_DSN` to a mail server's address.

An install keeps what it started with. `docker compose down -v` forgets everything, to start again.

Sepia answers only on this machine, over plain HTTP. To run it for a firm, use [`deploy/prod`](#running-it-for-a-firm).
To serve this one beyond this machine anyway, put something in front that adds TLS, and add `--secure-cookies` to
`sepia-engine http` in `deploy/start.sh`: its cookies are then only sent over HTTPS, and browsers are told to keep to
it. If that proxy adds `X-Forwarded-For`, add `--forwarded-for` too, so a run of wrong passwords holds back the address
that made them and not the proxy.

### What this setup leaves out

The image has none of the programs the Backups app runs, such as `pg_dump`, `age` and `restic`. `deploy/prod` has them.

### Upgrading it

`docker compose pull`, then `docker compose up`, moves to the latest release and keeps your data. Update the checkout to
match with `git pull`.

**From 0.1.0:** back it up first. The new version keeps its data in fewer tables, and its first start moves what's there
into them, in one step that either finishes or changes nothing. 0.1.0 doesn't start on it afterwards.

When the new version first starts, it sends what was approved in the last 7 days and still applies.
Anything approved before that isn't sent: its record says so, and you ask for it again if it's still needed.

`scripts/update_test.py` updates a whole install of the last release and checks that nothing in it is lost. GitHub runs
it before a release, and when a change touches the setup or the store. To run it here on an image you built:

```bash
py -3 scripts/update_test.py --to sepia:local
```

### Building the image

`docker compose up --build` builds it from the checkout, after changing the code. On 16 cores and 16 GB the first build
takes about 37 minutes, and a later one 8. It fetches crates from crates.io, the app's npm packages, the connectors'
Python packages and ONNX Runtime. To build without fetching crates, run `sh deploy/crates/vendor.sh` first, where cargo
is installed. It copies them from the machine's cargo cache, and fails if one is missing: `cargo build` fetches it.

### The models in the images

Both images have three small models, about 300 MB, and download nothing while they run. One finds passages by meaning,
one puts the best of them first, and one reads [scans](#scans). [deploy/MODELS.md](../deploy/MODELS.md) says where each
is from.

Another model goes in the `data` volume, which comes before the image's own. This fetches one Sepia knows, and checks it
against its known hash:

```bash
py -3 deploy/get_model.py bge-reranker-v2-m3
docker compose cp data/models sepia:/sepia/data/
```

Each model is loaded when it's first needed, which takes about a second, and let go after five minutes without use.

### The showcases and the shakedown

Each showcase runs a sample from a fresh install to its measured result, with one command and no account anywhere:

```bash
docker compose -f compose.yaml -f samples/unseen/showcase/compose.yaml run --rm showcase          # order to cash
```

For the others, put `adventureworks` (supply chain), `crm` (master data) or `maritime` (sanctions screening) for
`unseen`. Each of those is a stack of its own: `sepia-supply-chain`, `sepia-master-data` and `sepia-screening`. Each
sample's `SHOWCASE.md` says more, such as [unseen's](../samples/unseen/SHOWCASE.md). [The shakedown](shakedown.md) runs
Sepia against local mail, payment and sign-in servers, with cargo, Node, Python and Docker:
`sh deploy/shakedown/check.sh`.

## Running it for a firm

`deploy/prod` runs Sepia on one server, such as a VPS. The server's DNS name must point at it, with ports 80 and 443
open, and 5433 too for BI tools. From `deploy/prod/`:

```bash
cp .env.example .env    # the domain, the store's password and the secrets key; .env.example says how to make each
chmod 600 .env
docker compose up -d --build
docker compose logs sepia    # the one-time code that makes the first admin
```

`.env` needs three values. Compose won't start without them, and nothing has a default password: `SEPIA_DOMAIN`, the
name Sepia is reached at; `SEPIA_STORE_PASSWORD`, letters and digits only (`openssl rand -hex 24`); and
`SEPIA_SECRETS_KEY`, what every login, token and key is sealed with (`openssl rand -hex 32`).

**Keep a copy of `SEPIA_SECRETS_KEY` somewhere other than this server.** A backup's sealed logins only open with it.

### What runs

- **Caddy** gets a certificate from Let's Encrypt for `SEPIA_DOMAIN`, redirects HTTP to HTTPS, sets HSTS and strict
  headers, and passes requests to Sepia. Only Caddy (80 and 443) and Sepia's SQL server (5433, over TLS) are reachable
  from outside, and the mail server's ports if you [turn it on](#storage-and-mail-on-this-server).
- **The store** is `pgvector/pgvector:pg17`, tuned for a server with 4 GB, on a network with no way out. No port of it
  is published. `SEPIA_STORE_SHARED_BUFFERS` (1GB) and `SEPIA_STORE_CACHE_SIZE` (3GB) fit it to another size: about a
  quarter and three quarters of the memory the server has.
- **Sepia** is the engine, the worker, the connectors, the app and the app packs, without the samples
  (`deploy/prod/Dockerfile`). It runs as its own user on a read-only filesystem, with `/sepia/data` and its `model` and
  `blobs` folders on volumes. `deploy/serve.sh` runs the engine with its agents, and the outbox worker beside it.
- **Garage**, file storage, waits idle until it's turned on.
- **SQL Server's driver** isn't built in. The `mssql` connector needs Microsoft's ODBC Driver 18 or 17.
  `SEPIA_SQLSERVER_ODBC=1` in `.env` (the build argument `SQLSERVER_ODBC=1`) adds driver 18, **which accepts Microsoft's
  licence for it.**

A variable not named in `deploy/prod/docker-compose.yml` doesn't reach Sepia from `.env` alone. To give Sepia a source's
login or a key by variable, add it to the `sepia` service's `environment` too.

### Production mode

With `SEPIA_PROD=1`, which compose sets, the engine won't start without `SEPIA_SECRETS_KEY`, or with one that isn't 64
random hex digits; with `SEPIA_ALLOW_LOCAL_SERVICES=1`; or behind the proxy without `SEPIA_PUBLIC_URL` as an `https://`
address. Each refusal says how to fix it, and never quotes the key.

### Health, stopping and upgrading

`GET /api/health` needs no account. It answers 200 when the store answers and the worker is there, and 503 otherwise.
`docker compose stop` lets the engine finish the requests it's answering and the outbox the call it's sending, within
the 60 seconds compose gives them.

**Upgrading:** back up first. In `deploy/prod`, run `docker compose up -d --build` from a newer checkout. Elsewhere,
stop the server, any syncs and the outbox worker, replace both `sepia-engine` and `sepia-worker`, which have to be the
same version, then start them. Each runs the store's new migrations as it starts. A migration waits at most 10 seconds
for a table something still running is using, then stops with an error that says so, and the next start carries on. An
older version doesn't start on a newer store.

### Released images

`.github/workflows/release.yml` makes them on a `v*` tag, or by hand with a version such as `v0.4.0` or `v0.4.0-rc.1`.
It writes a CycloneDX SBOM of each image, scans each with Trivy, where a critical finding with a fix stops the release,
and pushes to `ghcr.io/lucas19919/sepia`:

| Tag | What it is |
|---|---|
| `VERSION` and `latest` | The server's image, `deploy/prod/Dockerfile`, for Intel and AMD |
| `VERSION-quickstart` and `latest-quickstart` | The one `docker compose up` runs, for Intel, AMD and ARM |

A version with a pre-release part doesn't move `latest`.

To make a release:

1. On `staging`, run `sh scripts/test.sh full --all`. GitHub's own checks run everything but the browser tests.
2. To try the images first, run the workflow by hand on `staging` with a version such as `v0.4.0-rc.1`.
3. Open a pull request from `staging` into `main`, and merge it with a merge commit, never squashed, so the two branches
   keep the same history.
4. Tag `main` with the version, such as `v0.4.0`.

A fix that can't wait goes from a branch of `main` into `main`, is released, and then `main` is merged into `staging`.

To run the server's image instead of building it, set `image:`
in `deploy/prod/docker-compose.yml` and drop `--build`. None has SQL Server's driver, which is Microsoft's: for that,
build the server's image with `SEPIA_SQLSERVER_ODBC=1`.

## Backups and restore

There are two ways, and both encrypt with [age](https://age-encryption.org) to a key kept off the server.

### From cron: backup.sh

```bash
15 3 * * * sh /opt/sepia/deploy/prod/backup.sh >> /var/log/sepia-backup.log 2>&1
```

Run as root, it dumps the store with `pg_dump --format=custom` and counts every table's rows, both inside one snapshot,
so they're of the same moment. It adds `/sepia/data` and the managed services' folders, and encrypts the lot. The
archive, `sepia-<time>.tar.age`, is renamed into place only once it's whole. The server needs Docker, `tar`, `sha256sum`
and `age`. Sepia has to be running.

| In `deploy/prod/.env` | |
|---|---|
| `SEPIA_BACKUP_AGE_RECIPIENT` | Needed: the public key (`age1...`). Make the pair on another machine with `age-keygen -o sepia-backup.key`, and keep that file there |
| `SEPIA_BACKUP_DIR` | Where archives are kept, `/var/backups/sepia` unless it's set |
| `SEPIA_BACKUP_KEEP_DAYS` | For how many days, 14 unless it's set |
| `RESTIC_REPOSITORY`, `RESTIC_PASSWORD_FILE` | A copy off the server with restic |
| `BORG_REPO`, `BORG_PASSCOMMAND` | A copy off the server with Borg |

### From Sepia: the Backups app

The Backups app does the same from the browser, nightly at 03:00 UTC, and encrypts to a recovery key made there. **That
key's file is downloaded once: keep it off the server.**

- **Where to:** restic sends each backup to every destination: storage on this server, an S3, R2 or B2 bucket, an SFTP
  server or NAS (pinned when its address is private), a Hetzner Storage Box, or WebDAV.
- **How many:** 14 daily, 8 weekly and 12 monthly are kept.
- **Checked:** every Sunday the newest is restored into a scratch database, `<store>_check`, and counted table by table.
  A check that fails waits in Decisions. Sepia's store user needs `CREATEDB` for it, which `deploy/prod`'s has.
- **Room:** a backup is made whole in `SEPIA_BACKUP_WORK` before it's sent, so that disk must hold one.

After losing the server, get the archive with `restic -r <destination> restore latest --target .`, giving the recovery
key's public key (`age1...`) as the password, and restore it with `restore.sh` as below.

### Restoring: restore.sh

```bash
sh deploy/prod/restore.sh --check ARCHIVE -i KEYFILE   # checks it restores, and changes nothing
sh deploy/prod/restore.sh ARCHIVE -i KEYFILE           # restores it
```

`KEYFILE` is the age key file, or set `SEPIA_BACKUP_AGE_IDENTITY` to it. `--check` opens the backup, checks its
checksums, restores the store into a scratch database and checks every table has the rows it was backed up with.

Without `--check`, once all of that passes, it backs up how things are now, unless `--no-backup-first` is given (this
needs `SEPIA_BACKUP_AGE_RECIPIENT`). Then it stops Sepia, swaps the scratch database in for the store in one
transaction, replaces `/sepia/data` and each managed service's volume the backup holds, and starts Sepia again. The
store as it was is kept as `sepia_before_<time>`, until you drop it by hand.

## Storage and mail on this server

**Files.** Garage runs beside Sepia, idle, on a network only Sepia shares. Turning on Cloud storage in Build's Apps,
under Systems (`/build/systems/storage`), makes a file store for Drive and a destination for Backups there. Sepia makes
and seals its secrets, and nobody types them.

**Mail.** A firm with no mail provider can run Stalwart, as the Compose profile `mail`.

1. Set `SEPIA_MAIL_HOST` in `.env` to the mail server's name, such as `mail.firm.example`, with ports 25, 465 and 993
   open.
2. Copy `deploy/prod/sites/mail.caddy.example` to `mail.caddy` beside it, so Caddy gets a certificate for that name.
3. Run `docker compose --profile mail up -d`.
4. Turn it on in Build's Apps, under Systems, at `/build/systems/mail`, whose steps cover the domain, the DNS records
   and the mailboxes.

Mail goes out directly, or through Postmark, Amazon SES, Resend or SMTP2GO, which is suggested when port 25 is blocked
or the address has no reverse DNS. The relay's key is sealed, or comes from `SEPIA_KEY_MAIL_RELAY`.
`SEPIA_MAIL_PUBLIC_IP` gives the server's address where Sepia's own public address isn't it, and `SEPIA_DNS_RESOLVER` a
resolver to ask instead of the one in `/etc/resolv.conf`.

## Settings, logins and keys

### A source's login

It comes from `SEPIA_SOURCE_<SOURCE>_DSN`, such as `SEPIA_SOURCE_ERP_DSN` for the source `erp`, or is given once in
Build's Connect, checked against the source and sealed. The variable wins when both are set. Never put a login in a file
of the model.

A login typed in Connect goes to a database on the network only over TLS. For one without it, on a network you trust,
set the variable instead, with `?sslmode=disable`.

### Keys and secrets

Chat tokens and sign-in secrets are pasted once in Settings, and model keys in Build's Agents, checked with their own
system, and sealed in `sepia.sealed_keys` under `SEPIA_SECRETS_KEY` (ChaCha20-Poly1305, bound to what each key is for).
A sealed key is never shown again, logged, put in an error or the audit log, or given to a model, and goes only to its
own system's hosts. If `SEPIA_SECRETS_KEY` changes, what was sealed with the old one has to be given again.

A key can come from an environment variable instead, which wins over a sealed one. Its name must start with
`SEPIA_KEY_`: Sepia reads no other variable as a key, so nobody in the app can name `SEPIA_STORE` or a source's login
and have it sent somewhere.

| Variable | What it's for |
|---|---|
| `SEPIA_KEY_SLACK_BOT_TOKEN`, `SEPIA_KEY_SLACK_APP_TOKEN`, `SEPIA_KEY_SLACK_SIGNING_SECRET` | Slack |
| `SEPIA_KEY_DISCORD_BOT_TOKEN`, `SEPIA_KEY_DISCORD_PUBLIC_KEY` | Discord |
| `SEPIA_KEY_TEAMS_APP_ID`, `SEPIA_KEY_TEAMS_TENANT_ID`, `SEPIA_KEY_TEAMS_CLIENT_SECRET` | Microsoft Teams |
| `SEPIA_KEY_SIGN_IN_SECRET` | The sign-in provider's client secret |
| `SEPIA_KEY_SCIM_TOKEN` | The directory's SCIM token |
| `SEPIA_KEY_SIEM_TOKEN` | The SIEM the audit log is sent to |
| `SEPIA_KEY_GOOGLE_CLIENT_ID`, `SEPIA_KEY_GOOGLE_CLIENT_SECRET` | Sepia's app at Google, for [signing in with Google](#signing-in-with-google-microsoft-or-salesforce) |
| `SEPIA_KEY_MICROSOFT_CLIENT_ID`, `SEPIA_KEY_MICROSOFT_CLIENT_SECRET`, `SEPIA_KEY_MICROSOFT_TENANT_ID` | The same at Microsoft. The tenant is only for an app of your own organisation |
| `SEPIA_KEY_SALESFORCE_CLIENT_ID`, `SEPIA_KEY_SALESFORCE_CLIENT_SECRET` | The same at Salesforce, with `SEPIA_SALESFORCE_LOGIN_URL` for a sandbox or My Domain |
| any other `SEPIA_KEY_` name | A model endpoint's key, named with `--key-env` |

### Signing in with Google, Microsoft or Salesforce

An access token pasted in Connect runs out, Google's and Microsoft's after about an hour. Signing in with the system
itself lasts: Sepia seals a login that renews itself. Each firm registers its own app for this, once per system. Give it
this address to come back to, exactly:

`https://<your Sepia>/api/manager/sources/<google|microsoft|salesforce>/callback`

On your own machine that's `http://localhost:8080/...`, with Sepia opened at `localhost` too. Then set the app's client
id and secret where Sepia runs and start it again. The tiles then say "Sign in with Google" or "Sign in with Microsoft".

**Google**, in the Google Cloud console:

1. Turn on the Google Drive API and the Gmail API, whichever you connect.
2. Set up the consent screen, and add the scopes you need: `drive.readonly` for Google Sheets, `drive` for the Drive
   app, `gmail.readonly` and `gmail.send` for Email.
3. Make an OAuth client of the type "Web application" with the address above.

Choose "Internal" if the firm has Google Workspace. While an "External" app is in "Testing", Google ends each sign-in
after seven days. Published, it shows a warning until Google has reviewed it, since it reads Drive or Gmail. A sign-in
also ends when somebody takes it back, after six months unused and, for Gmail, when the password changes.

**Microsoft**, in the Entra admin centre, under App registrations:

1. Register an app with the platform "Web" and the address above. For your own organisation only, set
   `SEPIA_KEY_MICROSOFT_TENANT_ID` to its directory (tenant) ID.
2. Add these delegated permissions of Microsoft Graph, with `offline_access`: `Files.Read.All` for Excel in OneDrive,
   `Files.ReadWrite.All` for the Drive app, and `User.Read`, `Mail.Read`, `Mail.Send` and `Calendars.Read` for Email.
3. Make a client secret. It runs out on the date you choose, and connections stop until a new one is set and they're
   signed in to again.

**Salesforce:** a connected app with the address above and the scopes `api` and `refresh_token`.

Whoever signs in decides what Sepia can read, so use an account that sees only what it should. Nothing of a login is
shown again, and only the person who started a sign-in, still signed in to Sepia, can finish it.

### Where Sepia runs

| Variable | What it does |
|---|---|
| `SEPIA_PUBLIC_URL` | The address people open Sepia at |
| `SEPIA_PYTHON` | How Python is run for the connectors, `python` unless it's set |
| `SEPIA_DRAFTS_DIR` | Where a draft of the model keeps the rows it samples until it's published or left, `data/onboarding` unless it's set. Two installs that run from one folder need one each |
| `SEPIA_MODELS` | The folder that holds the models Sepia runs itself |
| `SEPIA_APPS` | The folder that holds the app packs, such as `samples/apps`. Unset, it's looked for above the program |
| `SEPIA_FILES_ROOT` | The folder a Files or OpenSanctions source chosen in Connect has to be inside |
| `SEPIA_FACTURX_XSD` | A Factur-X schema to check e-invoices against, instead of the one Sepia comes with |
| `SEPIA_ALLOW_LOCAL_SERVICES` | `1` lets connectors, channels and sign-in reach this machine and plain HTTP. For tests only: production mode refuses it |

### Which addresses Sepia may reach

- **A cloud's metadata service** is never reached, by name, by address or by what a name resolves to.
- **A source on a private network.** In production, a source's connector reaches a private address (RFC 1918,
  Tailscale's `100.64.0.0/10`, IPv6's unique local addresses) only when an admin has pinned exactly that `host:port` for
  that source. To pin one, send `POST /api/manager/sources/peer` with
  `{"name": "lake", "host": "100.64.0.7", "port": 22}`, or `"host": null` to take it away. Outside production, the
  network is reached without a pin.
- **An AI model** may be any OpenAI-compatible server, on this machine or the firm's private network too.
- **Channels** send only to their vendor's own hosts.

### AI models

Every model is managed in Build's Agents, under Models, or from the command line: the ones that answer, draft and read
PDFs, the ones for search, reranking and scans, and those Sepia runs itself, under This machine. A provider's model says
the highest level it may receive, and the compartments, none until they're named. Nothing above that is ever sent to it.

Models has a tile for Anthropic, OpenAI, Google Gemini, Mistral, Azure OpenAI, Fireworks AI, Together AI, Groq,
Cerebras, OpenRouter, Hugging Face, Nebius, DeepInfra and Ollama. Paste a key, and Sepia lists the models it may use.
Anything else that speaks OpenAI's API goes under Any other API. OpenRouter, Hugging Face and DeepInfra show their list
to anyone, so a wrong key only shows once the model is asked to answer, before it's added.

Under **Used for**, each job has a line that says which model does it. Whoever asks the copilot may pick another of the
models that answer, in the box they ask in. Only models their question may go to are offered.

```bash
sepia-engine ai add MODEL_DIR ours --url https://... --model ... --runs external --highest-level internal --key-env SEPIA_KEY_OURS
sepia-engine ai assign MODEL_DIR copilot ours      # a job is copilot, modelling, documents, agents, agent:ID, embeddings, reranking or scans
sepia-engine ai assign MODEL_DIR reranking local:bge-reranker-v2-m3   # one on this machine, or off
sepia-engine ai test MODEL_DIR ours
sepia-engine ai list
```

`documents` reads PDFs, and `agents` is for every agent without its own. When an agent's model changes, any room it
earned to act alone ends. Fine-tuning a model of your own needs a GPU server, which
[deploy/fine-tune-runner](../deploy/fine-tune-runner/README.md) describes.

## Sign-in and the directory

Password sign-in always works. A sign-in lasts 12 hours. Ten wrong passwords for one name from one address in 15 minutes
make that address wait, not the name.

**The firm's own provider** (WorkOS, Authelia, Authentik, Google Workspace or any OpenID Connect provider) is set up in
Settings, with `https://SEPIA_DOMAIN` as Sepia's address and `https://SEPIA_DOMAIN/api/sign-in/oidc/callback` as the
callback. `deploy/prod/.env.example` lists each provider's issuer. Only a person who has an account here, linked to who
they are at the provider, gets in.

**Provisioning over SCIM 2.0.** Make the token in Settings, Sign-in, under Directory, where it's shown once, and give
the provider it and `https://SEPIA_DOMAIN/scim/v2`.

- **People** made over SCIM start at the lowest level, with no password. SCIM only sees people linked to the provider,
  so the first admin is out of its reach. Deleting a person disables their account, which stays for the audit log.
- **Groups** are mapped in Access, Directory, each to a role and the most its members are cleared for. Until some group
  is mapped, groups change nobody. Once one is, **everyone the provider keeps is cleared for exactly what their mapped
  groups give together**, and a manager can't raise anyone past their groups by hand.
- **Access ends at once.** `active: false`, deleting a person, or losing a group at a sign-in ends every browser sign-in
  they have and their token, before the answer goes back.

## From the command line

Building needs Rust, Node and Python. The images use Rust 1.98, Node 24 and Python 3.12. From the repository's root:

```bash
pip install -r connectors/requirements.txt
py -3 deploy/get_model.py
docker compose -f deploy/docker-compose.yml up -d --wait
sh samples/adventureworks/seed.sh
```

`deploy/docker-compose.yml` starts three databases for this machine only: the store on 55440, a sample ERP on 55441 and
the tests' store on 55442. Then sync the sample:

```bash
export SEPIA_SOURCE_ERP_DSN=postgresql://erp:erp-dev@127.0.0.1:55441/adventureworks
cargo run -p sepia-worker -- sync samples/adventureworks --store "host=127.0.0.1 port=55440 user=sepia password=sepia-dev dbname=sepia"
```

It prints one line of JSON: `ok`, and either the sync's numbers or `errors`, each with a `path` and a `fix`. On Windows,
add `--python "py -3"`.

Build the app, set a person's password and serve it on http://127.0.0.1:8787. `sepia-engine` is
`cargo run -p sepia-http --`, or `target/debug/sepia-engine` once it's built, and `sepia-worker` is
`cargo run -p sepia-worker --`:

```bash
cd app && bun install --frozen-lockfile && bun run build && cd ..
sepia-engine person password samples/adventureworks dana        # type the password, then Enter
sepia-engine http samples/adventureworks --store "host=127.0.0.1 port=55440 user=sepia password=sepia-dev dbname=sepia"
```

In `deploy/prod`, run either in the container, where the store is already set, such as
`docker compose exec sepia sepia-engine audit verify`.

### sepia-engine

Every command but `sdk generate` takes `--store DSN`, or reads `SEPIA_STORE`. Run it without arguments for every flag.

| Command | What it does |
|---|---|
| `http MODEL_DIR` | Serves the app, the API, MCP over HTTP, SCIM and SQL. `--host` and `--port` (127.0.0.1:8787), `--app DIR`, `--agents`, `--secure-cookies`, `--forwarded-for`, `--worker PATH`, `--python COMMAND`, `--sql-host`, `--sql-port`, `--no-sql` |
| `serve MODEL_DIR` | Serves MCP on stdio, as the actor whose token is in `SEPIA_TOKEN` |
| `sql MODEL_DIR` | Serves the governed SQL views alone. `--host`, `--port` |
| `person password MODEL_DIR ID` | Sets a person's password, read from stdin |
| `person mail MODEL_DIR ID --address ADDRESS [--digest on\|off]` | Sets where a person's mail goes |
| `actor add MODEL_DIR ID --kind person\|agent\|service --level LEVEL` | Adds an account, and prints its token once. `--compartments a,b`, `--model-limit LEVEL`, `--works-for PERSON`, `--secret-env VARIABLE` |
| `agent set MODEL_DIR ID --task TEXT --handles Type.rule,Type.rule` | Says what an agent does. `--most-steps N` |
| `agents MODEL_DIR [--once]` | Runs the internal agents, as `http --agents` does |
| `ask MODEL_DIR QUESTION [--session ID]` | Asks the copilot once |
| `ai add`, `ai assign`, `ai unassign`, `ai list`, `ai test` | Sets up [AI models](#ai-models) |
| `mail setup MODEL_DIR --system SYSTEM --app-url URL [--digest-hour HOUR]` | Names the system the daily digests go through |
| `mail MODEL_DIR [--once]`, `slack MODEL_DIR [--once]` | Queues digests, and posts chat notices, which `http` does by itself |
| `sdk generate MODEL_DIR --lang ts\|py --out DIR` | Writes the [typed client](#the-typed-sdk) |
| `eval run MODEL_DIR --as PERSON --agent AGENT --set SET [--endpoint ENDPOINT]` | Replays an agent on decisions people already made, writing nothing. `eval show` prints the results |
| `audit verify [--json]` | [Checks the audit log](#checking-the-audit-log) |
| `dataset export MODEL_DIR --out DIR` | Exports copilot and agent sessions for fine-tuning, as `sft` or `dpo` |

### sepia-worker

| Command | What it does |
|---|---|
| `sync MODEL_DIR --store CONNECTION` | Reads the sources and loads the store. `--only SOURCE,...` reads just those. `--raw DIR`, `--connectors DIR`, `--python COMMAND` |
| `outbox MODEL_DIR --store CONNECTION` | Sends what actions call out for, and reads mail, until it's stopped. `--once` does what's due |
| `onboard COMMAND NAME` | [Onboarding](#onboarding-from-a-source-to-a-model) |
| `check-source NAME --connector CONNECTOR` | Says whether a source answers with its login |

`sepia-engine http` runs syncs on the schedules set in Build, with the worker beside it: every 5, 15, 30, 60, 180, 360,
720 or 1440 minutes, for all sources or each one.

## Onboarding: from a source to a model

Build's Connect does this in the browser, as whoever's signed in. From the command line, a person says who they are with
`--by`. `py -3 samples/unseen/seed.py` makes the database this reads:

```bash
export SEPIA_SOURCE_ERP_DSN=postgresql://erp:erp-dev@127.0.0.1:55441/unseen
sepia-worker onboard start firm --goal "See which customers owe us money that's overdue" --source erp=postgres
sepia-worker onboard profile firm
sepia-worker onboard endpoint firm --endpoint ours --url https://... --model ... --runs external --highest-level internal --key-env SEPIA_KEY_OURS
sepia-worker onboard draft firm
sepia-worker onboard show firm
sepia-worker onboard approve firm --by rosa --part Customer
sepia-worker onboard request-changes firm --by rosa --notes "Protect the bank account."
sepia-worker onboard publish firm --by rosa --out models/firm
sepia-worker sync models/firm
```

Each also takes `--store`, or `SEPIA_STORE`, and prints one line of JSON. `onboard abandon firm` ends one that won't be
published, and deletes its samples.

- **What a model sees.** Always names, statistics and the shapes of values. Values only if its endpoint is cleared for
  the highest level and every compartment the draft and the firm's people have (`--compartments A,B`), or if a person
  passes `--allow-samples --by NAME` for that run, which goes on the record. Columns that look sensitive never do.
- **What's approved.** A person approves what the types share, each type, and each action on it. If the agent changes a
  part, it needs approving again. What's new or changed and nobody approved is published at the highest level: its
  records can only be read there, and its actions need that level and two people's approval. The rest stays as it's
  live.
- **Publishing** a first model once something else is live puts the two together. `--replace` writes it over the live
  model instead.

### Fixing, growing and rolling back

A draft can start from the live model's folder instead of from nothing:

```bash
sepia-worker onboard start fix_1 --from models/firm --fix-run 12             # a sync that stopped, from the manager's runs
sepia-worker onboard start fix_2 --from models/firm --fix-quarantine Order   # an Order's rows waiting in quarantine
sepia-worker onboard start grow_1 --from models/firm --goal "Also see the deliveries." --source crm=postgres
sepia-worker onboard start back --from models/firm --roll-back 1 --by rosa   # version 1 again, as a change
```

**One change is open at a time for what people ask.** While it is, another source or another request in Build joins it
instead of starting a second one, and is read and drafted on top of it. From the command line that's `join`, and
`leave-out` takes out what joined and isn't drafted yet, such as a source nobody can reach:

```bash
sepia-worker onboard join grow_1 --goal "Also see the deliveries." --source crm=postgres --from models/firm
sepia-worker onboard leave-out grow_1
```

A fix, a gap, a watch and an app stay changes of their own. If someone publishes another change first, publishing this
one puts it on top of theirs. What people approved stays approved where it's still exactly that. A part both changed
waits for a person to look at it again, and if the two don't fit together, it waits to be drafted again.

Publishing or rolling back in Build reads the sources at once, so what the change brings is there when that sync ends,
without waiting for the next one's turn. From the command line, run `sync` yourself.

A rollback has nothing to draft, and a part of it that lets anyone see more than the live model does waits for review.
A rollback or an app's change can't be put on top of a newer model, so it starts again from that one.

`--add-types YAML` and `--add-fields JSON` add [types Sepia owns](#types-with-several-sources-or-none) and fields to
them with no model drafting. `--install-app PACK_DIR [--joins JSON]`, `--install-custom-app APP [--joins JSON]`,
`--update-app PACK_DIR`, `--update-custom-app APP`, `--uninstall-app APP` and `--edit-views APP --views JSON` change the
[apps](#apps). All go through the same review.

## How a sync works

A sync first checks that the model compiles, then that every source has the tables it needs, so one run reports
everything missing. The connectors write each needed table to Parquet in `data/raw/<sync>/`, which is deleted when the
sync ends. One left by a sync that was killed goes with the first sync a day later. Embedded DuckDB runs each binding,
and rows that fail a check, or whose required link has no good target, go to quarantine with their reasons. One Postgres
transaction then loads what differs: if anything fails, nothing changes. The search index and the signals catch up last,
or in the next sync.

A source that can't be read, or has changed shape, is left out of that sync and reported, and the others still load. Two
syncs never run at once. Only someone cleared for everything in the model sees a quarantined row.

### Reading only what changed

A binding with `incremental: { column: ..., full_every: ... }` is read by what changed since its last read. Every
`full_every` reads the table is read whole, **which is what catches a deleted row**. Each table's place is kept in
`sepia.sync_cursors`. A place the system has forgotten, such as a Stripe event older than thirty days, makes the
connector read the table whole instead, and the sync's `cursors_expired` names it. A table that a query or a transform
reads is always read whole, and the sync's `read_whole` says so.

### Staged transforms

A model folder's optional `transforms.yaml` names DuckDB SQL steps between the synced tables and the bindings, for when
a source's tables don't match the model one to one:

```yaml
transforms:
  - name: order_values
    inputs: [erp.public.auf_p]
    sql: SELECT belnr, SUM(mng * pr_ct) AS value_ct FROM erp.public.auf_p GROUP BY belnr
    checks: [{ not_null: belnr }, { unique: belnr }]
```

Each step reads only the tables and earlier steps its `inputs` name, and `materialize: view` makes it a view. A binding
reads it as `transforms.order_values` in its `query`. A check or SQL that fails, or a column that's gone, holds the step
and every step after it: the types they fill keep their last good rows, and the problem comes to Decisions. DuckDB's own
message goes to the worker's log only, since it can quote a value.

### Types with several sources, or none

A binding with `sources: [crm, billing]` and a `query` joins tables from each, named with their source first, as
`billing.v1.customers`, and its `source_key` names the record across them. It only runs when every one of its sources is
read. Otherwise its records keep their last values, and the sync's `joins` says why.

A type no binding fills is Sepia's own: its actions are the only way its records are made and changed, and a sync never
touches them. A rollback that takes such a type out keeps its table and rows in the store.

## Connectors

A login is `SEPIA_SOURCE_<SOURCE>_DSN` or given in Connect. The registry in `crates/core/src/connectors.rs` declares
each connector, and every system on Build's Connect.

| Connector | Reads | Login |
|---|---|---|
| `postgres` | A Postgres database's tables | `postgresql://USER:PASSWORD@HOST:5432/DATABASE` |
| `mysql` | A MySQL database's tables, read-only | `mysql://USER:PASSWORD@HOST:3306/DATABASE` |
| `mssql` | A SQL Server database's tables, read-only | `mssql://USER:PASSWORD@HOST:1433/DATABASE` |
| `stripe` | Customers, invoices and subscriptions | `sk_test_...` or `rk_test_...`. **Test keys only** |
| `salesforce` | An org's objects | `https://ORG.my.salesforce.com?access_token=TOKEN` |
| `hubspot` | Contacts, companies, deals, notes, calls, tasks and meetings, with the fields a firm added itself | `https://api.hubapi.com?token=TOKEN` |
| `shopify` | A shop's customers, orders and their lines, products, variants, stock and locations | `https://SHOP.myshopify.com?client_id=ID&client_secret=SECRET`, or `?token=shpat_...` |
| `jira` | A Jira Cloud site's issues with the fields a firm added, projects and people | `https://SITE.atlassian.net?user=EMAIL&token=TOKEN` |
| `snowflake` | A Snowflake database's tables and views, read-only | `https://ACCOUNT.snowflakecomputing.com/DATABASE?warehouse=WAREHOUSE&token=TOKEN[&role=ROLE]` |
| `rest` | Any REST API, by the entities its profile lists | `https://HOST?key=KEY` |
| `files` | Excel, CSV, JSON, JSON lines and Parquet in a folder, here or in a file store | `/path/to/folder`, or the file store's own login |
| `lake` | The files and folders of a file store, and what the files say | `https://ENDPOINT/BUCKET[/FOLDER]?key=KEY&secret=SECRET[&region=REGION]`, or an `sftp://` one, below |
| `mail` | A mailbox, and sends from it | `smtp://USER:PASSWORD@HOST:587?from=ADDRESS&imap=993`, and others in [Mail](#mail) |
| `webhook` | Nothing: an outside service that actions call | `https://HOST/PATH?auth=bearer&token=TOKEN` |

- **MySQL and SQL Server** are read in a read-only session over TLS, verified for the host's name with the system's
  trusted authorities. Track a time set on every change, such as `updated_at`, or a key that only grows. A `DATE` column
  can't be tracked.
- **Stripe** tracks `created`. With a restricted key that can't read events, only new records are read between whole
  reads. Amounts are in cents, so a zero-decimal currency like JPY needs its own `sql` in the binding.
- **Salesforce** tracks `SystemModstamp`, and **HubSpot** `hs_lastmodifieddate`.
- **HubSpot** lists only what the token may read. A field marked as sensitive isn't read, and tickets, products, quotes,
  emails and custom objects aren't either.
- **Shopify** tracks `updated_at`. Make an app in the Dev Dashboard of the shop's own organization with the scopes
  `read_customers`, `read_orders`, `read_all_orders`, `read_products`, `read_inventory` and `read_locations`, and install
  it in the shop. Without `read_all_orders`, Shopify gives only the last 60 days of orders. Stock and locations are read
  whole each time.
- **Jira** tracks `updated`. Make an API token without scopes at id.atlassian.com. Sepia sees what its person sees, so an
  issue with a security level is read too if they may see it: bind `security_level` to what may be seen in Sepia.
  Comments, worklogs and attachments aren't read.
- **Snowflake** tracks a timestamp or a whole number. Use a user and a role of its own that may only select, with a
  programmatic access token and a network policy that lets Sepia's server in. Each read runs on the warehouse you give.
- **Retries.** A web API that answers 429 or 5xx is tried up to five times, never more than a minute apart.
- **One that hangs.** A connector that gets nowhere for 20 minutes while it reads a source, 5 while it sends or is
  tried, or 3 while it reads mail, is ended, and what was asked of it fails and says so.
- **Refresh tokens.** When a system rotates one, Sepia seals the new one into the source's login. It can't change a
  login that comes from a variable, so give a login with a refresh token in Connect.
- **Time zones.** A Postgres source can be in any zone. Every other connector reads UTC only.

### Files in a folder

The folder is on Sepia's own machine, or in a file store: **Google Sheets** and **Excel in OneDrive** in Connect read a
folder there, and `files` takes any login of [the file stores](#file-stores). A sheet somebody keeps up to date then
keeps its records up to date.

Each file is a table, `files.<name>` at the top of the folder and `<folder>.<name>` one folder down. Or a profile,
`connectors/<source>.yaml` with `type: files`, names each table's file or pattern, such as `exports/*.csv`, with its
format, delimiter, encoding, key and column types. A column's type is otherwise found from its first 10,000 values, and
a postcode with a leading zero stays text. Each table also has `_file` and `_file_modified`: a binding that tracks
`_file_modified` reads only files whose contents changed. A row taken out of a file goes at the next sync when the table
is one file, and at the next whole read when it's several.

In a workbook each visible sheet is a table: `files.<name>` for the only one, or else `files.<name>_<sheet>`. The
headings are found under a title, and a profile's `sheet` and `header` name them when they aren't. A formula is read as
the value Excel last worked out, and a time of day as a fraction of a day. A workbook whose sheets spread over more
than 10 million cells isn't read.

Nothing outside the folder is read: a pattern can't hold `..` or an absolute path, and a link out of it is skipped. An
error names the file and line, and never quotes a value.

### File stores

The `lake` connector lists an S3-compatible store (AWS, MinIO, R2, Wasabi and the like), WebDAV, SFTP, Google Drive or
OneDrive, for the Drive app. An SFTP login is
`sftp://HOST[:PORT]/FOLDER?user=USER&password=PASSWORD&host_key=SHA256:...`, and the server's host key is checked before
the password goes anywhere. There's one file store per firm: giving another login replaces the first.

Without a folder in its login, a Google Drive is only the account's own My Drive, never what others have shared with it.
Names that start with a dot are left out of every store, and over SFTP a link is never followed, nor written through.

A sync lists the store. The outbox worker then reads what each new or changed file says, one at a time and at most
25 MB each, and keeps its text at the file's own level, so search finds it for whoever may read the file. The file
itself isn't kept.

- **What's read:** PDF, Word, PowerPoint, Excel, text, CSV, HTML and JSON, and Google Docs, Sheets and Slides. Hidden
  sheets are left out. `.doc`, `.xls`, `.ppt` and LibreOffice's files have no text Sepia finds. [Scans](#scans) are read
  on this machine, once their model is there.
- **When a file goes** from the store, its text goes from Sepia after the next sync. A value read from it keeps the
  passage it was read from, for whoever could read the file.
- **When a file can't be read,** it's tried again after 1, 5, 15 and 60 minutes, then once a day.
- **To turn it off,** use **Search inside files** under Filing in Build's Apps, under Systems. Then a file is read only
  when somebody opens it. What has been read stays until its file goes.
- **On the audit log,** each file read is `read_file` by `outbox`, with its path and never what it says.

Upload, move, rename and delete are actions, through approvals and the outbox. When a folder is set under Filing in
Build's Apps, under Systems, such as `{type}/{title}`, files put on records and finalized documents are also filed
there, tried again after 1, 5, 15 and 60 minutes.

### Writing a connector

A connector is a class in `connectors/sepia_connectors`, on the base in `base.py`, and an entry in the registry.
`python -m sepia_connectors verbs` lists its verbs. Sepia doesn't call `watch` or `provision`. For reading by what
changed it implements `changes(schema, name, out, track, cursor)`, and raises `CursorExpired` when its system has
forgotten a cursor. An error says what went wrong in Sepia's own words, never the system's, which could quote a value or
the login.

## Imports and dropped files

A spreadsheet is imported from Build's Data, or by dropping it on a type's list, through the type's own create
action. A type a source fills can't be imported into, since its next sync would disagree. The limits are 25 MB a file,
50,000 rows and 200 columns, as CSV or `.xlsx`, not `.xls`. Columns are recognised in the nine languages of
`crates/core/src/lexicon.txt`, where another can be added.

A PDF is read on this machine first, then by the model set for `documents`, or for modelling when none is. **Its level
is settled before any model is asked:** the higher of the list's type and the type its wording matches, raised by a mark
of its own such as `Confidential` or `Vertraulich`. A file with an unclear mark, or a scan, where a stamp may not have
been read, is kept at all its dropper is cleared for. A model not cleared for that is sent nothing, not even the name.

Once it's read, it waits in the Decisions of whoever dropped it, each value beside where it stands on the page. Nobody
else is told of it until it's a record.

## How rows become one record

Rows match when they hold equal, non-null values for every property of an `identity` key, and that carries through a
chain of matches. Only exact values match, so a binding normalises what it needs to, such as `lower(email)`. If matching
rows hold two different values for one key, all of them go to quarantine, and anything that requires them waits too. A
record already merged keeps its last good values.

When a source's row goes away, the record keeps what only that source gave it, and `source_missing` becomes true once
all its rows have gone. Near matches are only suggested, in Decisions, for a person to confirm. Types of over 100,000
records aren't compared for them.

## Apps

An app is a pack: a folder with an `ontology.yaml` holding its types, and an `app.yaml` laying out its screens. It may
also hold `bindings.yaml`, `transforms.yaml`, `connectors/<system>.yaml` and `templates/<file>`. None of it is code. The
packs in `samples/apps` are `crm`, `projects`, `email`, `billing`, `subscriptions`, `web_delivery`, `drive` and
`backups`. The second to the sixth need CRM installed first. Email also needs a mailbox, Subscriptions a billing system,
Drive a file store and Backups a destination.

Installing, updating or uninstalling one is a change to the live model, reviewed and published like any other. A type an
app takes over is no longer written by a sync, so sync first for the latest. Uninstalling drops no rows, so installing
it again finds them.

When a new version of Sepia brings a newer version of an app, or you save a new version of your own, Build's Apps offers
to update it. An update brings in what the app changed and keeps what you changed: fields and rules added to its types,
its tabs, and who may see what. Where both changed the same thing, yours stays. One that lets anyone see more of what's
there already waits for review, and so does one of your own that sends something nobody has reviewed. An update can't
turn a field into another kind of value, so give the new one its own name.

Save a pack of your own from Build, or with `POST /api/manager/apps/save`, and it's checked as an install would check
it. Three rules hold for every pack: a system's profile never says where the system is or how to sign in; each new
operation it brings on another system has to be reviewed by a person who may manage apps before an action can call it;
and its SQL is one statement that reads no file, address or database catalog.

## How an action reaches another system

If an action calls another system, its run and the outgoing call are saved together, and the outbox worker sends them.
`deploy/prod` runs it. Elsewhere, run it beside the server:

```bash
cargo run -p sepia-worker -- outbox samples/crm --store "host=127.0.0.1 port=55440 user=sepia password=sepia-dev dbname=sepia_crm"
```

It runs until it's stopped, and `--once` sends what's due. A call that's safe to repeat is tried up to five times with
the same key. One that may or may not have gone through is `unknown`, is never retried by itself, and waits in Decisions
for a person to settle. [The engine's README](../crates/engine/README.md#how-an-action-runs) has every case.

**A webhook** calls an outside service that isn't a source. Its profile has `connector: webhook` and, for each
operation, a `webhook:` with the method and a path whose `{param}`s are filled from the call. Its login is
`https://host/base?auth=bearer|hmac&token=...`, and every call goes to that one host. Each call carries the run's key as
`Idempotency-Key`, and with `auth=hmac` an `X-Sepia-Signature` of `sha256=` the HMAC of the timestamp and body. Only the
fields the operation `returns` are kept.

## Mail

A mail system is a profile in the model's `connectors` folder with `connector: mail`, such as
`samples/unseen/model/connectors/mail.yaml`. Each operation is one message, with its subject and text in its `mail:`
section. The outbox worker sends it, and people's digests, and reads mail back. The login, `SEPIA_SOURCE_<SYSTEM>_DSN`,
says how:

| Login | How |
|---|---|
| `smtp://user:password@host:587?from=sender@firm.example` | SMTP with STARTTLS unless `security` says `tls`. Without TLS only to a server on this machine |
| the same with `&imap=993` | Replies too, over IMAP. `imap_host` is the SMTP server unless it's set, `imap_security` is TLS unless it says `starttls`, and `mailbox` is `INBOX` unless it says another |
| `jmaps://user:password@mail.firm.example?from=hello@firm.example`, or `jmaps://:API_KEY@...` | JMAP, for a server such as Stalwart |
| `gmails://`, `m365s://` | Gmail and Microsoft 365, over their own APIs. Microsoft 365 needs Mail.Read, Mail.Send and, for meetings, Calendars.Read |

- **It only reads.** The worker reads every half minute, and marks, moves and deletes nothing. The first read of an
  app's mailbox goes back 30 days. That mailbox is given in Build, Data, under Connect, or as
  `SEPIA_SOURCE_MAILBOX_DSN`.
- **What the firm sent** from its own mailbox joins its thread, over JMAP and with Microsoft 365. Mail nobody outside
  wrote back to isn't kept.
- **Meetings** come from the same two, from 30 days back to 90 ahead. One that isn't public there, such as
  one marked private, personal or confidential in Outlook, is never read. One that's called off, or goes from the
  calendar, stays in Sepia as called off.
- **A reply** is matched to the message it answers by In-Reply-To or References only, never by sender or subject. One
  that names nothing Sepia sent is held in Settings for someone who may manage.
- **A message that can't be read** never holds up the others. In its place Sepia keeps a line that says to open it in
  the mailbox: at once if it's too big or reading it hangs, and after 15 minutes if the server won't give it.
- **On a private network,** a mail server in production needs its `host:port`
  [pinned](#which-addresses-sepia-may-reach): the port mail is sent to, or JMAP's. It's then read over IMAP on 993 or
  143 too, under the same name.
- **A message that may have been sent** but was never confirmed is settled by a person, because mail can't be safely
  repeated.
- **With your own Stalwart 0.11,** turn off `session.auth.must-match-sender`: while it's on, every JMAP submission is
  refused with `forbiddenMailFrom`.

## Chat

[Slack](slack.md), [Discord](discord.md) and [Microsoft Teams](teams.md) carry each person's queue, decisions and an
agent's questions. Each is set up in Settings, Chat and email, with a ceiling: nothing above it is posted, even to
someone cleared for it. Only Teams needs Sepia at a public `https` address.

## BI tools over SQL

A BI tool, such as Power BI, Excel, Tableau, Metabase or psql, reads governed views over Postgres's own protocol, as a
service account, at its clearance. Each type and metric the account may read is a view, with only the columns it may
read, and each read is in the audit log.

Make the account in Build's Data, under External tools, which shows its password once, or from the command line, with a
secret of 32 characters or more:

```bash
SEPIA_SERVICE_BI_SECRET=... cargo run -p sepia-http -- actor add samples/adventureworks bi --kind service --level internal --secret-env SEPIA_SERVICE_BI_SECRET
cargo run -p sepia-http -- sql samples/adventureworks --port 5433
```

**Where it listens.** `sepia-engine http` serves it too, on 127.0.0.1:5433 (`SEPIA_SQL_HOST` and `SEPIA_SQL_PORT` change
that). With a certificate and key (`SEPIA_SQL_TLS_CERT`, `SEPIA_SQL_TLS_KEY`, PEM files read again for each connection)
it speaks TLS, and then takes a connection without it only from the same machine. Without them it refuses to listen
anywhere else. `deploy/prod` publishes 5433 with Caddy's certificate, so a tool connects with `sslmode=require`, or
Power BI's "Encrypt connection" ticked.

**Import rather than query live.** Each query reads its views again whole: under half a second over 10,000 records, 1 to
3 s over 100,000, and 4 to 8 s over 300,000. [Governed views](../crates/engine/README.md#governed-views) says what's in
a view.

## The typed SDK

`sepia-engine sdk generate MODEL_DIR --lang ts --out DIR`, or `--lang py`, writes a typed client made from the model.
External tools' Code, in Build's Data (`GET /api/sdk?lang=ts|py`) gives the same, naming only what whoever downloads it
may read or run. It needs nothing but the language, holds no rules, and makes each call through Sepia's guarded tools,
with an actor's token, which `sepia-engine actor add ... --kind agent` prints. [The engine's
README](../crates/engine/README.md#the-typed-sdk) says what each method calls.

## Outside agents over MCP

Add `https://YOUR-SEPIA/api/mcp` to Claude, ChatGPT, Cursor or another AI that speaks MCP. It sends its person to Sepia,
who signs in and allows it. It then acts as that person, at their clearance, until it's revoked in Settings, Profile or
Build, External tools, or they're deactivated. An AI in the cloud, such as claude.ai or ChatGPT, has to reach that address
from the internet. Claude Code and Cursor only need to reach it from the computer they run on.

To set Sepia up with an AI, paste `Set up Sepia with me: https://YOUR-SEPIA/setup.md` into it. It connects, asks which
systems the business runs on, gives a link to type each login on, and has the types drafted. A person publishes them.

Signing in is OAuth 2.1 with PKCE. The AI's token opens MCP alone and lasts an hour, its renewal token works once, and a
connection nobody used for 30 days ends.

An AI that can't sign in takes a token instead, made in Settings, Profile, under "Your AI", and shown once. It reads and
uses the tools, over MCP or HTTP, and nothing else: whatever changes Sepia itself, such as a setting or an account, needs
that person signed in. A new password ends all of a person's connections. Over stdio, `sepia-engine serve MODEL_DIR`
serves the actor whose token is in `SEPIA_TOKEN`.

A client working for a person can't decide or settle anything, and no tool takes a login. Instead `start_connect` gives
a link that lasts 15 minutes and works once, where a person signed in to Sepia types it.

## Checking the audit log

Every call an actor makes is in `sepia.audit`, which can only be added to. Each entry keeps a SHA-256
hash of what it says, and within seconds it's sealed into a chain, where each seal's hash covers the one before it.

```bash
sepia-engine audit verify --store "host=... dbname=sepia"   # add --json for a line of JSON
```

This says the chain holds, or names the first entry that's changed, missing or written around Sepia and exits with 1.

**Keep a copy somewhere else.** Anyone with the store's owner login could rewrite the whole chain from a break on, so
the copy that proves the log is the one that left:

- **An export** as NDJSON, one entry a line with its hashes, from Settings, Audit log, or
  `GET /api/audit/export?from=2026-12-01&to=2026-12-16` (`to` not included), for whoever may manage.
- **A SIEM,** set up on the same page with its https address and a bearer token or an HMAC key. The outbox worker sends
  the log there from the first entry on, 500 entries a batch, as
  `{"source": "sepia", "form": "sepia.audit/2", "events": [...]}`. With HMAC, each batch carries `X-Sepia-Timestamp` and
  `X-Sepia-Signature: sha256=HEX` over `TIMESTAMP.BODY`. A batch that isn't taken is tried again after half a minute.

## Erasing a person

The model says what's personal: a property with `personal: true`. Only a person who may manage, cleared for the highest
level and every compartment, can erase it. **It takes two of them,** since the one who asked can never approve it.

Erase personal data, under More on the record's page, first shows everything it touches, up to six steps away, with
what's kept by law and records a source still fills, whose values Sepia leaves as they are **for the firm to erase in
that system**. Once the source has dropped one, erase it here too. Once approved:

- **Their values** are blanked on each record, in its history, and in what was kept of a record merged into it.
- **What's about them goes too:** their email, notes, unfrozen attachments and search entries, conversations with Ask
  and agents that read their records, and the words in runs, signals, tasks, questions, links sent to them and
  quarantine. A run that still waits for approval is withdrawn.
- **Their name, address and the other names you gave them** are replaced with "Erased" in what else was written in
  Sepia, and the rest of the text stays: notes, email, messages Sepia sent, the reasons and messages of runs and
  approvals, signals, tasks, questions, conversations, what agents noted, evaluations, gaps, investigations, cases,
  watches, and saved views and boards. A name of one word isn't, nor one another record has too, since it may be
  somebody else's.
- **Training data** frozen from a conversation that read their records, or that names them, is emptied, and can't be
  trained on again.
- **A certificate** goes on the audit log, never with a value.

A record frozen by a finalized document stays as it is until 31 December of the eighth year after it was finalized (§
147 AO). Then Sepia puts its erasure in Decisions.

**What's left for you:** the mailbox itself, copies filed to a file store, other files that name them, which the preview
lists, and backups made before. The audit log keeps what was asked of it. Where other records name them, that stays too:
in those records' own fields and history, in what runs on them were given and gave back, and in what documents say of
them. So do a model already trained on their data, with what its training server kept, and training data exported to a
file: delete those yourself.

## Search

Searching combines exact values, words and meaning, with security in the same query, so what's hidden is never ranked.
One search covers records, and what documents and email say. A document is found by its words as soon as it's kept. The
outbox worker adds its meaning, and the email that came in, every half minute.

A document is cut into passages of up to 900 characters, each within one section and one page, and each is searched
together with the name of its document and section. So a question about one of ten alike contracts finds the right one.
The worker also looks through each document for the records it names, by number, email address or name, and shows it
beside them in Explore. After an update it goes through the documents already there, 200 at a time.

It then compares what a document says with what the record holds. If a contract says 21 days and billing says 30, that's
in Decisions, with the page beside it, for someone who may read both. Labels and plain sentences are read on this
machine. For the rest, set a model for documents in Build → Agents → Models. It's sent a document only if it's cleared
for the document and for every record the document is filed on, as they are then. Where a later document says something
else than an earlier one, the earlier one counts as past only if whoever may read it may read the later one too.
Otherwise both are compared.

When Ask, an agent or a tool searches, a second model then reads the first 10 passages against the question and puts the
best first. What a person types in the search box keeps search's own order, so it stays quick.

### The models for search

Two jobs under Models in Build's Agents, each with a model of its own:

| Job | What does it until you choose | What else may |
|---|---|---|
| Search | `paraphrase-multilingual-MiniLM-L12-v2`, on this machine | One of your own, or a provider's embedding model |
| Reranking | `mmarco-mMiniLMv2-L12-H384-v1`, on this machine, a third of a second on a laptop | `bge-reranker-v2-m3`, one of your own, a provider's, or off |

The usual search model is small, and can miss a short noun, or a question in another language than the document's.
`bge-reranker-v2-m3` puts more right answers first, and takes over two seconds a search on a laptop's processor, so it's
for a fast machine: `py -3 deploy/get_model.py bge-reranker-v2-m3`.

**After another search model is chosen,** the outbox worker reads every record, document and email again with it. Until
that's done, what isn't read yet is found by its words.

**A model of your own** goes in a folder in `SEPIA_MODELS`, named as you want to see it, with `model.onnx`,
`tokenizer.json`, `config.json`, `special_tokens_map.json` and `tokenizer_config.json`, and a `sepia.json` that says
what it does: `{"does": "search", "question": "query: ", "passage": "passage: "}`, where `question` and `passage` are
what the model expects before each, or `{"does": "rerank"}`.

**A provider's model** is tried as it's added. For reranking, Cohere (`https://api.cohere.com/v1`), Voyage
(`https://api.voyageai.com/v1`), Jina (`https://api.jina.ai/v1`), or a server of your own with vLLM or llama.cpp goes
under Any other API. **Record text, passages of documents and email, and search queries then go to a search model, and
the question and the passages it reads to a reranker,** up to the level and compartments each may receive. Anything
above goes by exact values and words only, and keeps search's order. Neither is sent a question from someone cleared for
more than it. A reranker that fails or takes over 10 seconds is left out of that search.

How close a match by meaning has to be differs from model to model, so Sepia measures it as a model is added, with
questions of its own. `--closest` sets it by hand, and `--dimensions` is for one whose vectors are longer than the index
takes, 2,000.

After changing a model, the cutting or the ranking, run `sh scripts/test.sh quick retrieval::`, which asks 76 questions
of 41 made-up documents and 8 emails. `SEPIA_TRY_SEARCH` and `SEPIA_TRY_RERANK` put the same questions to another model
on this machine.

### Scans

A page that's only a picture is read on this machine: a scanned PDF or a photo in the file store, on a record or in an
email, and a PDF or a photo dropped on a list. A file dropped on a list is read while its dropper waits, up to 20 pages or a
minute. Everything else is read by the outbox worker, one file at a time, PDFs before pictures. The picture
never leaves the machine. What it says is then searched like any file's text, at the file's own level.

| Model | Read right, of 159 names, numbers and amounts on 15 test scans | A page, on a laptop |
|---|---|---|
| `PP-OCRv6-small`, used until you choose | 147 | 1.9 seconds |
| `PP-OCRv6-medium`, from `py -3 deploy/get_model.py PP-OCRv6-medium` | 145 | 4.6 seconds |

Choose one, or turn it off, under Scans in Build's Agents, or with `sepia-engine ai assign MODEL_DIR scans off`. A file
already read isn't read again by the new one.

- **What counts:** a PDF's page with hardly any text of its own that's mostly a picture, and a picture of at least 500
  by 700 dots, so not a logo. The first 300 pages of a file are read.
- **How well:** clean scans and phone photos read almost without a mistake, and on poor, coarse ones almost a quarter of
  the values are wrong or missing. Sideways and upside-down pages are read.
- **When a scan can't be read,** it's tried again after 1, 5, 15 and 60 minutes.
- **On the audit log,** each is `read_scan` by `outbox`, with the document and the model, never what it says.

## The store

Everything is in one Postgres database with pgvector, whose tables come from the numbered migrations in
`crates/schema/migrations`. Records are in `objects."Type"`, one table per object type with typed columns, and
everything else is in the schema `sepia`: `links`, `identity` and `history` for the records, `runs`, `approvals` and
`outbox` for actions, `syncs`, `sync_cursors` and `quarantine` for syncs, `actors` for accounts, and `audit`.

**`sepia.quarantine` holds raw source rows, whatever their level,** and `sepia.onboardings` holds values in its profile
until it's published or abandoned. So anyone with the store's login can read what the guard would hide.

## Tests

`scripts/test.sh` runs them all. It runs Python as `py -3`: elsewhere than Windows, set `SEPIA_PYTHON=python3`.

```bash
sh scripts/test.sh quick guard::                 # one suite, named after its file: crates/http/tests/guard.rs
sh scripts/test.sh quick guard::a_viewer sync::  # a single test, and a worker suite, in one go
sh scripts/test.sh e2e unseen                    # the browser tests on one sample
sh scripts/test.sh full                          # what the branch's changes since staging need
sh scripts/test.sh full --all                    # everything, whatever changed
sh scripts/test.sh full --dry-run                # what `full` would run, and why, running nothing
```

**They need the containers in `deploy/docker-compose.yml`.** Every database a test makes is on the test store
(`SEPIA_TEST_STORE`, `127.0.0.1:55442` unless it's set), never on the store at 55440. The test store holds nothing worth
keeping: if it's ever broken, recreate it, as `deploy/docker-compose.yml` says. The MySQL and SQL Server connectors'
tests skip unless their databases run too, started from `deploy/` with
`docker compose -p sepia-core --profile connectors up -d test-mysql test-mssql`.

**`full` runs** nothing when only `*.md` or `docs/` changed, only the test suites that changed when nothing
else did, the app's checks and the browser tests on `unseen` when only `app/` changed, every cargo test when only
`crates/` changed, and everything otherwise. It takes a lock, so only one goes at a time on a checkout and its
worktrees. `SEPIA_TEST_LOCK` puts it elsewhere.

**On GitHub** every pull request runs the app's checks, the connectors' tests and the Rust tests, which `scripts/ci.py`
shares between machines by how long each took (`scripts/test-times.json`). A pull request into `staging` runs only the
Rust tests its change can reach:

| What changed | What runs |
|---|---|
| `app/`, `docs/`, `.githooks/`, `connectors/tests/`, the notes beside the README, and the scripts and workflows no Rust test needs (`UNREAD` in `scripts/ci.py`) | None: no Rust test reads them, and they're deleted before the tests run, so one that did would fail |
| `app/src/logos` and `app/src/i18n/de` | The crates' unit tests, since the connectors' read them |
| One suite in `crates/engine`, `http` or `worker` | That suite, and those that use its code |
| Anything else in a crate | That crate's tests, and those of every crate built on it |
| Everything else, such as `samples/`, `connectors/`, `deploy/`, `Cargo.lock` or `tests/` | All of them |

Every push to `staging` and every pull request into `main` runs all of them. The `rust` check passes only if the
machines' reports together hold every test. `python scripts/ci.py share 1/12` shows what a machine would run, and after
the tests change a lot, `python scripts/ci.py times FOLDER` takes new times from the reports of a pull request that ran
all of them. On a pull request into `staging` the worker's suites get a tiny search model
(`tests/fakes/small_model.py`), which finds nothing by meaning. The engine's suites and every full run get the real one.

**Where tests go.** Each crate's suites are modules of one test binary, `tests/all.rs`. A new file in `tests/` goes in
the list there, and a test fails until it does. The fakes in `tests/fakes` stand in for outside services and models.

**The app.** `bun run dev` in `app/` serves it on port 5173 and sends the API to the engine on 8787.
`bun run checks` runs the type check, the linter, the hygiene check, the unit tests and the build at once.
Only findings that aren't in `app/oxlint-suppressions.json` fail the linter.
`app/src/i18n.test.ts` fails on any word without its German in `app/src/i18n/de`.

**The browser tests** run on four samples that share nothing, so a screen that only works for one business fails. They
use Playwright's headless shell if it's installed, which opens no windows, and otherwise Edge. Where neither is,
`E2E_BROWSER_PATH` names a Chrome or Chromium, or every test fails with Playwright's "msedge is not found". `E2E_PORT`
moves the samples off 8791 and the ports after it, and `E2E_AT_ONCE` sets how many run at once.

## Limits

- **Tested against local stand-ins of their APIs:** Stripe, Salesforce, HubSpot, Shopify, Jira, Snowflake,
  Google Drive, Gmail, OneDrive, Microsoft 365, signing in with Google, Microsoft or Salesforce, Slack, Discord, Teams, file stores over S3, WebDAV and
  SFTP, and SCIM from Entra and Okta. Try yours with a test account first.
  [samples/crm](../samples/crm/README.md#running-it-for-real) says how for Stripe and Salesforce.
- **Encrypted backups** are tested with a stand-in for `age`, so restore one yourself before you rely on it.
- **E-invoices:** Factur-X and PDF/A files are checked by Sepia's own code, not by the official validators (Factur-X's
  Schematron and veraPDF). Put yours through those, and a DATEV export through DATEV, before you send real ones.
- **Stripe** is read with test keys only.
- **Profiles** read about 20,000 rows of each table. An ERP with thousands of tables needs a narrower profile.
- **Changing a column's type** in the model stops the sync with an error.
- **Invariants** that follow links or use money aren't checked on source rows. Each sync lists them under
  `invariants_not_checked`.
- **The first source** can't be a JSON API or OpenSanctions, which join a live model. Connect takes a database host by
  name or IPv4 address.
- **Files:** the `files` connector reads no XML, `.xls` or hidden sheets, and reads each file whole into memory. SFTP
  signs in with a password, not a key, and SMB shares aren't read.
- **Mail** that a rule moves out of the inbox isn't read. With Gmail and IMAP, neither is what was sent, nor a calendar.
- **Documents:** up to 200 files of 25 MB each at once. One dropped on a list makes one record, without its line items.
- **Scans:** handwriting isn't read, and an unclear scan can be read wrongly, so check what matters against the scan.
- **Signatures** are a typed name and an emailed code: a simple electronic signature, with no qualified certificate.
- **Public pages** have no captcha, and each server keeps its own rate limits. Any site can frame an embedded board.
- **SCIM** has no bulk operations, sorting, ETags, `/Schemas` or `/ResourceTypes`, and a filter is one attribute with
  `eq`. An account isn't made on a first sign-in with a provider.
- **BI tools** sign in with a password inside TLS, without SCRAM or client certificates.
- **An erasure** finds a person's name in other people's text only as it's written on their records or among their other
  names, not a first name alone or a misspelling. [What it leaves](#erasing-a-person) is for you to delete.
- **A confirmed match** between records of two types can't be undone in the app.
- **Rolling back** goes from the latest version of the model to the one before it.
