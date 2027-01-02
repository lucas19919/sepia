# Sepia

Sepia is the open-source ontology to run your business. It connects the systems you already have, such as databases,
your CRM, mail, spreadsheets and PDFs, and turns them into one live model: your customers, orders and invoices, how
they're linked, what counts as a problem, and what may be done about it. People, AI agents and apps all work from that
one model, on a server you run yourself.

https://github.com/user-attachments/assets/408699ee-b441-4d4f-880f-8c1de679e896

[Documentation](https://getsepia.dev/docs) · [Quickstart](#quickstart) · [Use cases](#use-cases) · [What's new](CHANGELOG.md) ·
[Contributing](CONTRIBUTING.md)

## Features

- **Connectors:** PostgreSQL, MySQL, SQL Server, Snowflake, Stripe, Salesforce, HubSpot, Shopify, Jira, REST APIs, S3,
  WebDAV, SFTP, Google Drive, OneDrive, mail, and spreadsheets in a folder, Google Drive or OneDrive. Files and whole
  folders can be dropped in: PDF, Word, PowerPoint, Excel, CSV, text and scans.
- **One record for each thing:** the same customer in two systems becomes one record, which keeps its history and where
  every value came from.
- **Signals and decisions:** rules say what needs attention, and what to do about it is one list, with alike records
  acted on together.
- **Governed actions:** nothing changes in another system except through an action with its own limits and approvals.
- **AI agents and a copilot:** on the models you choose, from Anthropic, OpenAI, Google, Mistral, Azure, Fireworks,
  Together, Groq, OpenRouter and others, or your own machine. Numbers in their answers link to the read they came from.
- **Apps:** CRM, Email, Projects, Billing, Subscriptions, Drive, Web delivery and Backups, or your own in plain YAML.
- **Access control:** every read is checked against what the reader may see and logged, for people and agents alike.
- **Works with your tools:** [Slack](docs/slack.md), [Discord](docs/discord.md), [Microsoft Teams](docs/teams.md),
  email, BI tools over SQL, your own AI over MCP by signing in, and an HTTP API with TypeScript and Python clients.
- **On a phone too:** open Sepia in the phone's browser and add it to the home screen.
- **English and German** throughout the app.

<img src="docs/images/decisions.png" alt="Decisions in Sepia: 247 late order lines as one thing to do, each with its supplier, how late it is and what it is worth, and three picked to ask about." width="840">

## Quickstart

You need Docker and Git.

```bash
git clone https://github.com/lucas19919/sepia.git
cd sepia
docker compose up
```

Open http://localhost:8080 and make the first admin with the one-time code in Sepia's log
(`docker compose logs sepia`). To start with example data instead of an empty workspace:

```bash
SEPIA_SAMPLE=unseen docker compose up      # an order system with overdue invoices
```

In Windows PowerShell that is `$env:SEPIA_SAMPLE="unseen"; docker compose up`. The example data only goes into a fresh
install. If you've already started an empty one, `docker compose down -v` deletes it so you can start again.

Then add an AI model in Build, Agents, Models, hosted or on your own machine. Sepia needs one to turn your systems into
a model of your business, and to run the copilot and the agents.

The first start downloads Sepia, for Intel, AMD and ARM machines, Apple's Macs included. To run your own changes to the
code, use `docker compose up --build`, which compiles everything and can take more than half an hour the first time.

This setup is for trying Sepia on your own machine. For a server with TLS and backups, see
[Running it for a firm](docs/operations.md#running-it-for-a-firm).

## Use cases

Each one runs on sample data, from a fresh install to a measured result:

- [Order to cash](docs/use-cases/order-to-cash.md): overdue invoices found, assigned and chased.
- [Supply chain](docs/use-cases/supply-chain.md): low stock ordered within a budget, and late suppliers followed up.
- [Master data](docs/use-cases/master-data.md): one customer across sales and billing.
- [Sanctions screening](docs/use-cases/sanctions-screening.md): shipments checked through chains of owners.

## Technical details

Sepia is a Rust engine and sync worker, a React app and Python connectors, on one Postgres database with pgvector.

| Path | What it is |
|---|---|
| `crates/ontology` | The ontology language: its [specification](crates/ontology/SPEC.md) and compiler |
| `crates/core` | Shared primitives: documents, sheets, connectors, audit sealing and text helpers |
| `crates/engine`, `crates/http` | The [engine](crates/engine/README.md), and the async server that runs it |
| `crates/chat` | Slack, Discord and Teams |
| `crates/ops` | Managed services, encrypted backups, and fine-tuning studio |
| `crates/worker` | Syncs, imports, OCR and the outbox that writes to other systems |
| `app` | The web app |
| `connectors` | The connectors |
| `samples` | Sample companies, and the app packs in `samples/apps` |
| `deploy` | Docker setups, with production in `deploy/prod` |

[Operations](docs/operations.md) covers running, securing, backing up, extending and testing Sepia.

## Status

Sepia is in active development. [Limits](docs/operations.md#limits) lists what to know before you run it for a firm.

## Contributing and security

[CONTRIBUTING.md](CONTRIBUTING.md) says how to build, test and send a change. Report vulnerabilities privately, as
[SECURITY.md](SECURITY.md) says.

## Licence

[Apache License 2.0](LICENSE)
