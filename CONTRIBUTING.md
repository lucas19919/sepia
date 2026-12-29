# Contributing

Thanks for helping. For anything bigger than a small fix, open an issue first, so the idea is agreed before the work is
done. Security problems go through [SECURITY.md](SECURITY.md), not a public issue.

## Setting up

You need Rust, Node 24, Python 3 and Docker. Start the databases the tests use:

```bash
cd deploy && docker compose -p sepia-core up -d store sample-erp test-store
```

Install [Bun](https://bun.com) 1.5.0, then the app's packages with `bun install --frozen-lockfile` in `app/`, and the connectors' with
`pip install -r connectors/requirements.txt`. Installing the app's turns on two git hooks: a commit lints the files it
changes, and a push checks the app if it changed. [docs/operations.md](docs/operations.md) says how to run each part, and the
[README](README.md#technical-details) where everything is.

## Branches

- **`main`** is the latest release. It's what people clone, so it always matches the image they download.
- **`staging`** is what's coming next. Every change lands here first.

Branch from `staging` and open your pull request into it, not into `main`.

## Testing

```bash
cargo check
sh scripts/test.sh quick guard::     # one suite, named as its file
sh scripts/test.sh e2e unseen        # the browser tests on one sample
sh scripts/test.sh full              # what your branch's changes need
```

New behaviour comes with its own test, and every new read with a guard test that something hidden stays hidden.

## What every change keeps

- Every read goes through `Engine::call` and the guard, and every call is in the audit log.
- Nothing a source holds reaches a model or an error message, unless the model is cleared for it.
- Logins and keys come from the environment, or are given once in the app and sealed. They never reach a log, an error, a
  model, or a host other than their own system's.
- Writes to other systems only go through actions, their approvals and the outbox.
- Nothing in the code knows a kind of business. Check a change on at least two of the samples.
- Every number a model writes cites the read it came from.
- A change to the language changes its [specification](crates/ontology/SPEC.md), its compiler and their tests together.
- A new table, column or index is a new numbered migration in `crates/schema/migrations`, added at the end of
  `MIGRATIONS` in `crates/schema/src/lib.rs`. A merged migration is never edited. A migration only adds, so the previous
  version keeps working on the new store.
- Screens use only the visual system's tokens and components, in `app/src/system.css`, and every word has its German.
- Comments, messages and docs are plain English. Every error says how to fix it.

## Sending it

Open a pull request into `staging` that says what's now true and how you tested it, with screenshots when a screen changed. By sending
one you agree that your contribution is under the [Apache License 2.0](LICENSE).
