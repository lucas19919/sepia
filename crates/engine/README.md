# The engine

The engine answers reads and runs actions through the security guard, and runs the loop behind the copilot and
Sepia's own agents. `crates/http` (`sepia-http`) serves it over MCP, HTTP, SCIM and SQL, and is the `sepia-engine`
program. [Operations](../../docs/operations.md) says how to run it, and the [language's
specification](../ontology/SPEC.md) what a model may say.

```bash
export SEPIA_STORE="host=127.0.0.1 port=55440 user=sepia password=sepia-dev dbname=sepia"
cargo run -p sepia-http -- actor add samples/adventureworks buyer --kind agent --level internal --compartments procurement
SEPIA_TOKEN=<the token it printed> cargo run -p sepia-http -- serve samples/adventureworks
```

`actor add` prints a token once, and only its hash is stored. `--model-limit LEVEL` caps an agent's clearance at what
its model may receive, and `--works-for PERSON` names who can't approve what it proposes.

## How a call goes

Everything an actor does is one `Engine::call(actor, tool, args)`, whether it comes from a screen, an agent, a chat
button, a BI tool or a program:

1. **Who's asking.** The account and its clearance, a level and compartments, are read again on every call, so
   disabling someone counts from their next call. A call made through a model, a chat or an embed carries that, and is
   capped at what the model or the chat may receive.
2. **Is it theirs to call.** A person's own tools are refused to agents and to a token. A type's own tool, such as
   `find_Invoice`, becomes the general tool it stands for before anything is checked.
3. **It runs.** A read runs in one read-only snapshot. Anything that changes something runs in a transaction that
   commits together with its line in the audit log.
4. **It's logged** in `sepia.audit`: who, at what clearance, the arguments, the model's version, what was withheld and
   which records came back. Refusals are logged too, and a call that can't be logged returns nothing.

Each audit entry is chained to the one before with a SHA-256 hash, and triggers refuse updates, deletes and `TRUNCATE`.
[Checking the audit log](../../docs/operations.md#checking-the-audit-log) says how to verify it and send it on. If the
last sync used a different model, nothing runs, because the stored levels may be out of date. A database error isn't
passed on, since it can quote a value: only its code goes to the server's log.

## What the guard hides

- **A record above the reader doesn't come back.** Its type needs their clearance, and its stored `_level` has to be at
  or below theirs. It answers `not_found`, word for word as a record that doesn't exist does.
- **A value above them is `{"withheld": true}`, never null.** The compiler works out what each property, link and
  function needs, including what a function reads through others. A function that follows a link into a hidden record is
  withheld, so an answer can show that a hidden record is linked, but nothing of what it holds.
- **No hidden record is counted.** Lists, totals, metrics, groups, links and queues count only what the reader may read.
- **Nobody can filter, sort or group by what they can't read.** It's refused, so nobody can test a hidden value by
  trying filters. `reachable` steps only through records the reader may read.
- **A signal shows only to someone who may read everything its rule reads.** An action somebody can't run doesn't
  appear. `allowed_if` runs on the full data, and the actor learns only whether it passed.
- **A past read is at today's clearance.** `read` with `as_of` hides what the reader can't read now, and a time the
  record was above them is refused like a time before it existed. History leaves no trace of a change they couldn't see.
- **What a person or a model wrote,** such as a reason, a note or a question, needs its writer's clearance to be read.
- **Text from outsiders comes back as `{"untrusted_text": "..."}`,** wherever it comes from, as data and never an
  instruction.
- **Quarantined rows** aren't reachable through any tool. Build shows them only to someone cleared for everything.
- **What's cut off says so.** A list of over 100 items gives `more: true`, and a metric returns its top 100 groups with
  `groups_total`. An expression may be at most 4 KB and nest 64 deep, and a read's SQL runs for at most 30 seconds.

## The tools

An agent, the copilot and an MCP client each start with seven tools: `orient`, `search_model`, `search`, `read`, `work`,
`open_work` and `report_gap`. The copilot has no `open_work`. `orient` gives a map of the model at their clearance,
their limits and what's waiting for them. When one of them discovers a type, by reading one of its records, following a
link to it or asking `orient` about it, it gains that type's own tools (`src/toolset.rs`): `find_<Type>` with a filter
for each value it may read, `measure_<Type>`, and `<Type>_<action>` for each action it may run. They run as `query`,
`metric` and `run_action`, and the copilot never gets an action's.

A type the actor can't read never becomes a tool, and calling one by name is refused like a tool that doesn't exist. An
agent keeps the types it used in its last ten runs, so its next run starts knowing them. Over MCP the server sends
`notifications/tools/list_changed` as the list grows.

### For everyone

| Reading | What it does |
|---|---|
| `orient(type?)` | The map, or everything the actor may do with one type |
| `search_model(query)` | Finds types, properties, links, measures, rules and actions by what they mean, in any language |
| `search(query, type?)` | Finds records by identifier, words or meaning, and passages of documents and email |
| `read(object, parts?, as_of?)` | A record in the same seven parts for every type: identity, values with their source, links, measures, signals, history, actions |
| `open(object)` | A record's properties, links, flags, what's in progress and the actions the actor may run |
| `query(type, filter?, ...)` | Records that match a CEL filter, with fields, sorting and `via` to follow links from a set |
| `metric(name, filter?, group_by?)` | A measure over a set, or by group |
| `compute(object, function)`, `history(object)` | One function on one record, and a record's past values |
| `linked(object, link)` | The records a link leads to |
| `neighbourhood(object)`, `path(from, to)` | What surrounds a record, and the shortest chain of links between two |
| `flags(type?, rule?, ...)` | Open signals, the most severe first |
| `documents`, `search_documents`, `read_document` | Documents, passages in them with page and citation, and one document in order |
| `open_file(object)` | What one file in the file store says, fetched now |
| `thread(object)`, `mailboxes(address?)` | An email thread's messages, and the mailboxes the reader may open |

| Acting | What it does |
|---|---|
| `prepare_action(...)` | When to use an action, what to read first, its parameters, and whether it's allowed. Changes nothing |
| `run_action(...)` | Runs an action. It comes back `done`, `waiting` or `pending` |
| `proposal(id, withdraw?)`, `proposals(...)` | Checks a run or takes one back, and lists the runs that need a person |
| `undo(id, reason, key)` | Runs a done run's undo action, with the values saved when it ran |
| `flag(object, severity, message)` | Raises a flag by hand |
| `work`, `open_work`, `update_work`, `hand_over` | Lists, opens, changes and passes on pieces of work |
| `report_gap(...)` | Says what the actor needed and the model doesn't have |

Agents also have `note` and `check_again`, their memory of a record, and `ask_person`, which asks a person about a piece
of their own work.

### For people

Only a person can call these. Those marked * need the person signed in as themselves: a token over MCP or HTTP is a
client working for them, often a model, and is refused.

| Tool | What it does |
|---|---|
| `decisions(kind?, group?, choice?)` | Every choice waiting on this person, late and severe first, alike ones grouped |
| `decision(id)` | What one decision needs: values before and after, what's sent where, why, and what's at stake |
| `decide`\*, `batches`, `decide_batch`\* | Approves or declines a proposal, or up to 100 alike ones, each decided and logged on its own |
| `settle`\* | Says what became of a run whose outcome is unknown |
| `stop_run`\* | Stops a run in its undo window |
| `close_flag`\*, `close_work` | Closes a flag raised by hand, or a piece of work |
| `decided(...)` | What's been decided, by whom, and what became of it |
| `agent_record`, `give_room`\*, `take_room` | An agent's record on each action, and letting it act alone up to a limit after ten clean approvals |
| `watch`, `watches` | Drafts a rule that raises a signal when a record, set or number changes or crosses a line |
| `gaps`, `set_gap_aside` | What agents and people couldn't find in the model, for whoever looks after it |
| `questions`, `answer_question`, `ask_access` | What agents asked this person, and asking for access to a record or value |
| `comment`, `mentions` | Notes on a record, and the ones that mention this person |
| `import` | Makes records from a CSV or XLSX through the type's own create action, one run a row |
| `data_health`, `what_changed` | Whether the data can be trusted now, and what's new since the last visit |
| `show_images`, `notifications`, `set_notifications`, `set_language` | The person's own settings |

### For Sepia's screens

These aren't listed for a model or an MCP client, and answer through the same guard:

| Group | Tools |
|---|---|
| Finding and exploring | `find`, `counts`, `spread`, `totals`, `titles`, `catalog`, `lately`, `seen` |
| Analysis | `analysis`, `measures`, `value` (an agent against its holdout, a measure against before Sepia) |
| Saved lists and boards | `lists`, `list`, `keep`, `pin`, `share`, `forget`, `export`, `export_chart`, `digest`, `embed` |
| Two records that may be one | `duplicate`, `decide_duplicate`\*, `undo_merge`\*, `possible_match`, `decide_match`\* |
| Files on a record, and dropped documents | `attach`, `attachments`, `attachment_file`, `filings`, `set_filing`, `retry_filing`, `set_reading`, `drop_file`, `dropped_files`, `make_from_file`\*, `remove_file` |
| What documents say | `document_says`, `fact`, `decide_facts`\*, `mentioned_in`, `decide_mention`\*, `set_document_kind`, `set_other_name` |
| Finalized documents, and pages for people outside | `finalized`, `document_export`, `public_links`, `send_for_signing`\*, `revoke_public_link`\*, `public_forms`, `set_public_form`\* |
| Erasing a person | `erasure_preview`, `start_erasure`\*, `erasure`, `decide_erasure`\* |
| The model and its sources | `model_map`, `changes`, `change`, `sources`, `connectors`, `sdk`, `governed_preview` |
| Testing agents | `agent_evals`, `agent_candidates`, `create_eval_set`, `run_agent_eval`, `eval_results`, `rate_answer`, `session_feedback` |
| Apps, people and what's running | `apps`, `overview`, `parts`, `save_parts`, `people`, `set_name`, `mentionable`, `working` |

Whoever has Build also gets its tools (`src/build.rs`), such as `build_status`, `install_pack`, `start_connect` and
`list_changes`. Publishing a change, pinning a private host, reviewing a pack's writes, turning on storage or the mail
server, and backups are a person's own, on Sepia's screens. A person outside the firm, on a signing link or a request
form, can call only the `public_*` tools of that page.

## Sepia's own types

Decisions, signals, agents, documents, sources, syncs, boards and changes to the model are types built into every
model (`src/tools/own.rs`). They're read with the same tools as a model's own, under the same guard:

| Type | One for each | Who may read it |
|---|---|---|
| `Decision` | run: what was proposed, who decided and why, what became of it | Whoever may see its action and its record |
| `Signal` | flag | Whoever may read its record and everything its rule reads |
| `Agent` | agent, with its record on each action | Whoever is cleared for all of it |
| `Document` | document, with what it's filed on (`about`) and names (`mentions`) | Whoever may read it and every record it's filed on |
| `Board` | board | Its owner, and whoever it's shared with |
| `Source`, `Sync`, `ModelChange` | source, load of the store, and change to the model | Whoever may manage |

A model can't use these names. They're changed only through their own tools: a waiting decision with `decide`, never
with `run_action`.

## How an action runs

```mermaid
stateDiagram-v2
    [*] --> waiting: eyes needed
    [*] --> done: no eyes, no call
    [*] --> pending: no eyes, a call
    [*] --> scheduled: no eyes, an undo window
    scheduled --> stopped: a person who may run it stops it
    scheduled --> done: its time is up, no call
    scheduled --> pending: its time is up, a call
    scheduled --> waiting: its time is up, and now it needs eyes
    waiting --> declined: a person says no
    waiting --> withdrawn: its proposer takes it back
    waiting --> done: approved, no call
    waiting --> pending: approved, a call
    pending --> done: the call worked
    pending --> rejected: the other system said no
    pending --> unknown: it may have happened
    unknown --> done: a person checked, and it did
    unknown --> not_done: a person checked, and it didn't
```

- **Who can run it.** `run` is what an actor needs for an action to exist for it at all. `eyes` says how many it needs
  from this actor: `0` runs at once, `2` needs one person, and `4` needs two.
- **Who can approve.** Only a person with the clearance to run it, who can read the record now. Not whoever proposed it,
  whoever it's on behalf of, or the person the agent that proposed it works for.
- **Limits.** `allowed_if` is checked when an action is proposed, when it's approved and before it's sent, on the full
  data. A local action is tried out as it's proposed, so nobody is asked to approve what can't work. One that would
  break an invariant is refused, and nothing changes.
- **An agent's room.** An agent given room on an action needs no eyes within it. Letting the agent do more ends its
  room.
- **Undo windows.** An action with `delay_seconds`, 10 seconds to a day, that needs no eyes is `scheduled` first. When
  its time is up, its limits and eyes are worked out again.
- **One at a time.** While a run is waiting, scheduled, pending or unknown, the same action on the same record is
  refused, which is what stops a double payment. `key` gives a retry of the same attempt the same run back.
- **Writing down.** A raised record isn't sent to a system cleared for less, even in a field the model releases, and a
  value from it can't land somewhere less protected.
- **What it changed.** A reply names only what the actor can read, and says `some_changes_withheld` when there's more.
- **New writes from a pack.** An operation on another system that an app brought is refused as `not_reviewed` until a
  person who may manage apps has reviewed it.
- **Deleting.** `delete:` takes a record out of every read, with its links and search entries. Its history stays. A
  finalized record is refused as `frozen`.
- **Flags.** There's one open flag per rule and record. A sync checks them all, an action checks its own record at once,
  and the outbox worker checks them all after anything changes, and at least daily.

### What leaves

The run and its outgoing call are saved in one transaction, with the values as they stand then.
`sepia-worker outbox MODEL_DIR --store ...` sends them, and logs each one in `sepia.audit` before it leaves.

| What came back | What happens |
|---|---|
| Worked | Its `on_done` changes apply, with `result` as declared in the profile |
| The system said no | Nothing changes, and it raises the `action_rejected` flag, with severity `high` |
| A connection error, a timeout or a server error, and the profile says `idempotent: true` | It tries again with the same key, up to five times, waiting longer each time, then goes to `unknown` |
| The same, and it's not `idempotent` | `unknown` at once |
| It worked, but its `on_done` changes can't apply | `unknown`, saying so, and keeping what it returned |
| The system said no, or the call couldn't start, after an earlier attempt that may have worked | `unknown` |
| Its limits fail before it's sent | `rejected`, or `unknown` after an earlier attempt |

An `unknown` run is never retried by itself. It still holds the action, because it may have happened, until a person
settles it with `done`, `done_without_changes` or `not_done`. A worker that stops part way through a call treats it the
same way.

## The copilot and agents

Sepia calls models at the endpoints a firm sets up, each with the highest level and the compartments it may receive.
Any OpenAI-compatible endpoint works, on this machine too. [AI models](../../docs/operations.md#ai-models) says how to
add one and give it a job.

- **The copilot** works at the clearance of the person asking, capped at what its model may receive. It reads and
  suggests, and changes nothing: whatever it suggests, the person decides. An answer says `capped_at` when the model may
  receive less than the person can read.
- **An agent** is an account with a task, a model, a trigger and its own clearance. `sepia-engine agents`, or
  `sepia-engine http --agents`, runs them every 30 seconds. It takes each flag once, up to ten a round, and hands on
  what it can't decide. Mentioned in a record's notes, an agent answers there, within what both it and the person asking
  may read.
- **Limits.** A copilot session is at most 12 turns and an agent's 15 unless set otherwise, 8 calls a turn, 5 changes,
  600 KB of conversation and 10 minutes. An agent can also have a daily limit on what it runs alone and a monthly cap on
  what its model costs.
- **A session stops if what it may read drops,** or if something it read is raised, since its turns would be sent again.
- **A holdout** is a share of an agent's items, chosen at random, that it leaves alone, so `value` can compare the two.

**Every number comes from a tool.** A model writes `[[1]]` where a number goes and says which result holds it, and Sepia
reads the value from that result itself. Each comes back with the tool and arguments it came from, the records it was
read from and, for a metric or a list, the query that lists the records behind it.

A number written in digits or words is refused and the model is told to fix it, in an answer, a reason, a message, or
text an action sends out. What's cited has to be something Sepia read, never a refusal or a model's own words. This
checks where a number comes from, not whether the sentence around it is right.

**On the record.** `sepia.model_calls` holds every call to a model: who for, which endpoint, its limit, tokens, outcome
and a hash of what was sent. `sepia.session_steps` holds what was said. A run an agent proposes keeps the parts of
records it read, so the person deciding sees them.

## Over MCP and HTTP

**MCP over stdio:** `sepia-engine serve MODEL_DIR`, as the actor whose token is in `SEPIA_TOKEN`:

```json
{ "mcpServers": { "sepia": { "command": "target/debug/sepia-engine", "args": ["serve", "samples/adventureworks"],
  "env": { "SEPIA_TOKEN": "...", "SEPIA_STORE": "..." } } } }
```

**MCP over HTTP:** `/api/mcp`. An AI signs its person in with OAuth 2.1 and PKCE (`ai_sign_in.rs`), or takes a token from
Settings, Profile. Both have:

- **Resources.** Each record is `sepia://Type/id`. `resources/list` names what's waiting for the client. Over stdio it
  can subscribe to up to 100 records and is told when one reads differently at its clearance.
- **Prompts.** `decide_signal`, `investigate_record` and `explain_number` hand over what the job needs, read as the
  client.

**HTTP:** `POST /tools/NAME` calls a tool with an actor's token as a bearer token. A token reads and calls tools, and
any other `POST` with one is refused as `signed_in_person_only`. A browser signs in for 12 hours with a cookie that
scripts can't read, and each change it makes needs an `X-Sepia: 1` header, which another site can't add. `GET
/api/health` needs no account.

## Governed views

A BI tool reads Sepia over SQL as a service account, at its clearance. Nothing is declared for it:

- **Each type the account may read is a view,** with a row for each record it may read and a column for each property,
  `one` link and record function it may read. What it can't read isn't a column at all. A money value is two columns,
  `NAME` and `NAME_currency`, and a link gives the linked record's id. Every view has `id`, `title` and `withheld`.
- **A value withheld in one row,** because it follows a link into a hidden record, is null there, and that row's
  `withheld` names it.
- **Each metric it may read is a view of one row,** named `Type_metric`, as `Order_open_count`. Grouping is done in the
  BI tool.

Only a service account signs in here, with its id and secret and any database name, and only the secret's hash is kept.

**How a read goes.** Each account has a sandbox database under a Postgres role with no rights in the store
(`crates/http/src/wire.rs`). Before a query runs, Sepia works out which views it uses, reads each through `Engine::call`
as the account, and loads the rows into the session. The client's own SQL then runs over only what the guard gave, and
the rows are dropped before the next query. A query has five minutes, which the client can't change. Each read is in
the audit log, `through` `sql`: its line has the view, its columns, how many rows it gave and a hash of their ids, and
the ids themselves up to 1,000.

Every query reads its views again whole, so import into the BI tool rather than query live. [BI tools over
SQL](../../docs/operations.md#bi-tools-over-sql) says how to set it up and how long a read takes.

## The typed SDK

`src/sdk.rs` writes a client for the model in TypeScript or Python, from `sepia-engine sdk generate MODEL_DIR
--lang ts|py --out DIR`, or from `GET /api/sdk?lang=ts|py`. Generated from a folder it names the whole model. Over HTTP
it's for a person with Build, and names only what they may read and run.

Each type has `find` (`query`), `get` (`read`), `measure` (`metric`), `linked`, and one method for each action
(`run_action`, with a `reason` and a `key`). `call(tool, args)` calls any tool.

Every call is `POST /tools/NAME` with the actor's token, so it's checked, approved and audited like any other. A value
comes back as itself, `{ withheld: true }` or empty, free text as `{ untrusted_text }`, and a refusal is thrown as
`SepiaError` with its `code`, `message` and `fix`. A client can name more than its token may read, and gets no more.

A name that would clash gets a trailing underscore, and an action named like one of the methods is `run_` it. The output
depends only on the model: `crates/http/tests/snapshots/sdk` keeps crm's and maritime's.

## Where things are

| In `src` | What it is |
|---|---|
| `engine.rs`, `audit.rs`, `actors.rs` | A call from start to end, the audit log, and accounts |
| `tools.rs`, `tools/`, `toolset.rs` | The tools, one file for each kind, and which ones an actor is shown |
| `acting.rs`, `waits.rs`, `queue.rs`, `batch.rs` | Actions and approvals, undo windows, and the decisions queue |
| `reason.rs`, `agents.rs`, `known.rs`, `llm/`, `evals.rs` | The reasoning loop, agents, what they know, and testing them |
| `channels.rs`, `mail.rs` | [Chat](../../docs/operations.md#chat) (providers live in `crates/chat`) and email to people |
| `manager/`, `sources.rs`, `connectors.rs`, `logins.rs` | Sources and their logins, and changes to the model |
| `settings.rs`, `setups.rs`, `directory.rs`, `oidc.rs`, `first_run.rs` | Settings, sign-in, and a new install's first admin |
| `erasure.rs`, `ops_hooks.rs` | [Erasing a person](../../docs/operations.md#erasing-a-person), and hooks into `crates/ops` (managed services, backups, studio) |

## Tests

```bash
sh scripts/test.sh quick guard::       # every read tool at every clearance
sh scripts/test.sh quick acting::      # every way an action can go
sh scripts/test.sh quick governed::    # governed views over SQL, at two clearances
sh scripts/test.sh quick reasoning::   # the loop, the gateway and agents, against a stand-in for a model
cargo test -p sepia-engine --test all real:: -- --ignored                   # the synced sample, against SQL written by hand
py -3 tests/agent/run.py claude        # an outside agent over MCP, with an account that has credit
```

Every suite is a module of one test binary, `tests/all.rs`. The suites that serve the engine over HTTP, MCP or SQL, such
as `guard`, `reasoning`, `slack` and `governed`, are in `crates/http/tests`, and `quick` finds a suite in either. A new
file in `tests/` is added to the list in `all.rs`, and a test fails until it is. `real` and `questions` copy the dev
store's `sepia`, on port 55440. The rest use the test store: see [Tests](../../docs/operations.md#tests).
