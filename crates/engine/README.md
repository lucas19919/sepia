# The engine

Answers reads and runs actions through the security guard, and runs the reasoning loop behind the copilot and internal
agents. `crates/http` (`sepia-http`) serves it over MCP, HTTP, SCIM and SQL, and is the `sepia-engine` program. Every call an actor makes goes through `Engine::call`, which checks its
clearance and logs the call. A read runs in one read-only snapshot, and anything that changes something commits
together with its log line.

```bash
export SEPIA_STORE="host=127.0.0.1 port=55440 user=sepia password=sepia-dev dbname=sepia"
cargo run -p sepia-http -- actor add samples/adventureworks buyer --kind agent --level internal --compartments procurement
SEPIA_TOKEN=<the token it printed> cargo run -p sepia-http -- serve samples/adventureworks
```

`actor add` prints a token once, and only its hash is stored. `--model-limit LEVEL` caps an agent's
clearance at what its model may receive, and `--works-for PERSON` names who can't approve what it proposes.
`serve` speaks MCP over stdio as that one actor, so an agent
connects with an ordinary MCP config. Each record is also a resource, `sepia://Type/id`, holding its semantic object:
`resources/read` reads it, and after `resources/subscribe` the server sends `notifications/resources/updated` when it
reads differently at the client's clearance. It looks once a second (`SEPIA_WATCH_EVERY_MS` changes that, which the
tests use to wait less), reads a subscribed record again only when something that could change it has moved, and each
of those reads is in the audit log, through `subscription`. A change to anyone's clearance counts as such a move, so a
client is told when its own changes. A connection subscribes to at most 100 records, and a write to the client that
fails ends serving at once.

The same server answers Streamable HTTP at `/api/mcp` (`src/mcp.rs`' `http`), with a person's token from Settings' Me as
the bearer, a session per `initialize` kept in memory for an hour, and no resource subscriptions. For someone whose role
has Build, either way lists Build's tools too (`src/build.rs`), all but the three only a person on Sepia's screens may
use; `serve --worker PATH` names the worker they run, which is otherwise found beside the engine.

`resources/list` names what's waiting for the client: the records its open work is on, then the open signals it may
read, most severe first, as `sepia://Signal/id`, a hundred to a page with `nextCursor`. Once it has listed them, it's
sent `notifications/resources/list_changed` when the first page reads differently. `resources/templates/list` gives the
address of any record and one template for each type it may read, Sepia's own included, from its orientation. These
reads are on the record through `resources`, and nothing above the client is named in them.

Three prompts do the jobs every client needs, before it knows the tools:

| Prompt | Argument | What it gives |
|---|---|---|
| `decide_signal` | `signal`, as `Signal/12` | The signal and its record, and the job: run the action that answers it (a person approves it if it needs one), ask a person with `open_work`, or say why nothing needs doing |
| `investigate_record` | `object`, as `Invoice/erp:500684` | The record, and the job: find out what's going on from its signals, history and links, changing nothing |
| `explain_number` | `number`, a measure's id, as `Invoice/erp:500684#measures.days_overdue` | The record's values and measures, and the job: say what the measure means, what it comes from, and check it again |

A prompt reads through `prompt`, hands the reads over as embedded resources, and counts them as the client's own: they
discover the type, so its tools grow. A prompt about something the client can't read is refused like one about
something that isn't there, with code -32602. An action the client runs names the parts of records it read on its
connection (the last 20 records, with when each was read) as its evidence, so the person deciding sees what it read.
Evidence the client sends itself is kept beside that as its say-so, under `given`.

```json
{ "mcpServers": { "sepia": {
  "command": "target/debug/sepia-engine",
  "args": ["serve", "samples/adventureworks"],
  "env": { "SEPIA_TOKEN": "...", "SEPIA_STORE": "..." }
} } }
```

## The orientation and tools that grow

Sepia's own agents, the copilot and an outside MCP client meet the model the same way (`src/toolset.rs`). Each starts
with seven tools, the core: `orient`, `search_model`, `search`, `read`, `work`, `open_work`, which is how it asks a
person for something, and `report_gap`, which says what it needed and the model doesn't have (see [Gaps](#gaps)). The
copilot can't ask anyone, so it has the other six. A person over MCP also has their own
tools, such as `decisions`, from the start, apart from `decide`, `decide_batch`, `settle` and `close_flag`: a client
over MCP works for them, often a model, and that isn't their eyes. Called anyway, through MCP, they're refused as
`not_over_mcp`, and the audit log says `through: mcp`.

`orient` is the first read. It says what the actor is for (an agent's task, or the copilot's job), its limits (each
action it may run, in words: alone, or when a person approves, with the condition when its eyes depend on the values;
its runs alone per day; what it has spent on models), what's waiting for it (its open work, and an agent's queue), and a
map at its clearance: each type it may read, what it means, its links to types it may read, its measures and its
actions, then Sepia's own types. It's names and meanings, about 2.4 KB on unseen. Nothing above the actor's clearance is
named in it: a type, link, measure or action it can't read, or a condition that reads what it can't, and its queue
counts only records it may read. `orient(type)` says all it may do with one type.

When it discovers a type, it gains that type's own tools from the next turn on. It discovers one by reading one of its
records (`read`, `open`, `neighbourhood`, `path`), following a link to it (`linked`), asking `orient` about it, or
using a tool for it. The tools are made from the model, for what the actor may read:

| Tool | What it does |
|---|---|
| `find_<Type>(filters…, sort?, descending?, fields?, limit?, offset?)` | Finds records with a filter for each value: a yes-or-no property or function as itself (`is_overdue: true`), an enum or string by its value, numbers, dates and money `_at_least` and `_at_most`, and each `one` link by its record (`customer: "Customer/erp:10095"`). It runs as `query` with a CEL filter Sepia writes, so a value is only ever a value |
| `measure_<Type>(name, group_by?, filters…)` | Works out one of the type's measures, or `count`, grouped by a `one` link or a plain value. It runs as `metric` |
| `<Type>_<action>(object, params, reason)` | Runs one action, with its typed parameters and, in its description, when to use it and what approval it needs. It runs as `run_action`. Over MCP it takes `key` too |

With the first type come the tools that follow from having a record: `linked`, `neighbourhood`, `path`, `proposal`,
`flag`, and for an agent `note`, `check_again`, `update_work` and `hand_over`. `hand_over` gives work only to an owner
who may read it at the higher of its own level and its record's, with what the record's type needs. In `work`, a title, note or outcome is
shown only to readers cleared as high as whoever wrote it, and an outcome, a person's words on closing it, always comes
marked untrusted, so channel posts, digests and agents built on `work` carry it the same way. The copilot gets only the reads, and
never an action's tool. What's shown only grows at its end, so the start of the list stays the same from turn to turn.
In Sepia's loop a follow-up starts knowing what its session discovered. Over MCP the server says `tools.listChanged`,
sends `notifications/tools/list_changed` after the call that discovered a type, and keeps what was discovered for as
long as the connection lasts.

One of Sepia's agents keeps its known world between runs (`src/known.rs`). Each type a call of a real run discovers is
kept in `sepia.known_types`, with when and in which session it was discovered and last used, and how often. Its next
run starts knowing each type it used in its last ten runs (`FORGET_AFTER_RUNS`), with their tools on its first turn, in
the order it discovered them, and `orient` says so under `you.known_types`. A type it hasn't used in ten runs drops out,
and comes back when it discovers it again. The known world is read again at the clearance the run holds now, so a type
it can't read any more drops out at once, though its row stays. A preview, the copilot and an MCP client keep nothing.

A type the actor can't read never becomes a tool: its tools aren't listed, and calling one by name is refused the same
way as a tool that doesn't exist, on the record. A filter, sort or field on a value it can't read isn't offered and is
refused. A type's tool is turned into the general tool it stands for in `Engine::call` before anything else, so it's
checked and logged as that call. The general tools below aren't offered to a model any more, but they still answer
through the guard, so an older session carries on and screens keep using them.

## The tools

| Tool | What it does |
|---|---|
| `orient(type?)` | The orientation, or with `type`, everything the actor may do with one type and the tools it gains for it. See [above](#the-orientation-and-tools-that-grow) |
| `search_model(query)` | Finds types, properties, links, functions, metrics, rules and actions by what they mean, in the actor's own words and any language, and says what's related to each |
| `search(query, type?)` | Finds records by exact identifier, the words in their titles, or what they mean, and without `type`, up to 5 `passages` of documents and email that answer it (`src/tools/passages.rs`), each with its citation or its thread. A message is found by whoever may read its thread now, and one held for its mailbox's readers by nobody here |
| `search_documents(query, object?, document?, limit?)` | Finds passages of documents by their words, an exact number or what they mean, best first, in every document, those on one record, or one. `matched` says which it was. Each comes back as untrusted text with its page, section and citation, and only from a document the reader may read together with every record it's linked to |
| `query(type, filter?, fields?, sort?, descending?, limit?, offset?)` | Filters records with CEL. `fields` are CEL too. An expression an actor sends may be at most 4 KB and nest at most 64 deep, counting brackets and `!` or `-` in front of a value, so one can't overflow a request's stack; a number has to fit in an `f64`, a `matches` pattern is at most 200 characters, and `offset` here and in `linked` and `flags` is at most 100,000. Each id in `ids`, at the top or in `via`, is at most 256 characters |
| `metric(name, filter?, group_by?)` | Runs a metric named `Type.function` |
| `read(object, parts?, first?, history?, as_of?)` | Returns a record's semantic object, in the same parts for every type: `identity`, `values` (each with the system, table and column it came from, when it last changed, and for a merged record what each system holds and which won; a value of a type made from several sources names the source and row its column says, and one the reader can't read names neither), `links` (handles with counts), `measures` (each record function, with the read that gives it again), `signals` (open and past), `history` (values changing, signals, actions proposed, decided and done, agents' notes and people's comments, with the signals and actions on what it links to) and `actions` (typed parameters, who may run them, approvals, context). `parts` asks for only some. Each part and item has an id, `Type/id#part.item`, to cite. `as_of` reads it as it stood at a past time: values from the history, the signals open then, the history up to then, and links where the history holds them (`shows: "then"`). Measures, actions and other links are today's and say `shows: "today"`. Sepia's own types aren't in the history, so they refuse `as_of` |
| `open(object)` | Returns a record's properties, links, flags, what's in progress on it and the actions the actor may run, and for a merged record, its source records and which one gave each value |
| `linked(object, link, filter?, fields?, limit?, offset?)` | Follows a link, or a function that gives a list of records |
| `history(object, property?)` | Returns past values |
| `compute(object, function)` | Runs one function on one record |
| `flags(type?, rule?, severity?, filter?, counts?, limit?, offset?)` | Lists open flags, most severe first, with `total` and each one's record and title. `filter` is a condition on the flagged records of `type`, read at the reader's clearance. With `counts`, how many are open for each rule instead |
| `prepare_action(object or type, action, params?)` | Returns when to use an action, the values to read first, its parameters and eyes, and whether it's allowed. On a record, a parameter named for one of its properties, of the same kind, has that value as `now`, if the actor may read it, so an edit starts from what's there. Changes nothing |
| `run_action(object or type, action, params?, reason, key, on_behalf_of?)` | Runs an action. It comes back `done`, `waiting` or `pending` |
| `proposal(id, withdraw?)` | Checks a run, and takes back one you proposed until it's decided |
| `proposals(state?, type?)` | Lists runs that need a person, or with `type` those on that type's records, as a board marks a move waiting for approval |
| `undo(id, reason, key)` | Runs a done run's undo action, with the values saved when it ran |
| `flag(object, severity, message, evidence?)` | Raises a flag by hand |
| `thread(object)` | The messages of a thread an app keeps as one, such as Email's (`src/tools/threads.rs`), oldest first: each one's direction, when, and whether it quoted earlier mail, was cut short, was sent by a machine, had attachments or was sent by a run. Its subject and text come back as `untrusted_text`, as do its HTML (`images: true` shows its remote images once), cleaned by `src/mailsafe.rs` with its tracking images counted and gone, and its attachments' names. Each message gives its `cc`, `files` and `warnings`; the thread gives `warned`, its `drafts` waiting for a person's Send and what's `proposed` from it. Read only through `visible`, or for a held thread through a mailbox the reader may open, so a thread raised above the reader is `not_found`, the addresses only to a reader cleared for the thread's `correspondent`, and each message's subject only to one cleared for its `subject`. See [Mail kept as threads](#mail-kept-as-threads) |
| `show_images(sender)` | Always shows the remote images in one sender's mail, for this person alone (`sepia.mail_image_senders`). Tracking images never show. Only a person, from their own account |
| `mailboxes(address?)` | The mailboxes on the mail server Sepia runs that the reader may open (`src/tools/mailboxes.rs`): their own, those shared with them, and the shared ones their role and clearance read, each with how many threads they can read in it. With `address`, one mailbox's threads, newest first. A mailbox they may not open is answered as one that isn't there |
| `open_file(object, limit?)` | Opens a file as it is now, which a data lake lists, such as Files' `File` (`src/tools/files.rs`): a record of a type a binding fills from a source whose connector is `lake`. The guard checks the record first, then the worker fetches that one file with the source's login, which the engine never holds, and reads its text. The document engine keeps it at the record's level after any raise and its type's compartments, linked to it as `contents`, and it comes back as passages marked untrusted, cited `Document/<id>#chunk.<n>`, with `read_document` for more. Only opening the file, and the outbox worker reading it for search, write that document: `ingest_document` refuses its id (`open:...`), and the id of any document the caller can't read, as `id_taken`. A file someone may not read is refused as one that isn't there, and the lake is never asked. The copilot and agents may open a file too, at what their model may receive, and it's on the audit log with the record it opened. Nothing that reaches the lake without Sepia comes back |

People get more, which agents aren't offered and can't call, because only people count as eyes, or because they're
a person's own:

| Tool | What it does |
|---|---|
| `decisions(kind?, limit?, groups?, group?, choice?)` | The decisions queue: every choice waiting on this person, ordered by what's at stake and when it's due, with how many of each kind; or by what to do, with one group in full. See [The decisions queue](#the-decisions-queue) |
| `decision(id)` | The decision view: everything needed to decide one proposal or outcome. See [The decision view](#the-decision-view) |
| `decide(id, decision, note?)` | Approves or declines a proposal |
| `batches(key?)` | Alike proposals waiting on this person, to decide together. See [Batches](#batches) |
| `decide_batch(ids, decision, note?, batch?)` | Approves or declines a batch: each decision as its own `decide`. See [Batches](#batches) |
| `settle(id, outcome, result?, note?)` | Decides a run whose outcome is unknown, once someone's checked the other system. It's `done`, `done_without_changes` or `not_done`. Not whoever proposed it, asked for it, or has the agent that did working for them, as for `decide` |
| `close_flag(id, note?)` | Closes a flag raised by hand, or left by a rejected call |
| `comment(object, text)` | Comments on a record, as the person. Anyone who may read the record reads it. `@id` in the text mentions a colleague, who must be able to read the record, or nothing is saved. `@` and an agent's id asks the agent, which must be on, have a model and be able to read the record within what the person may read: it answers in the notes. It's in the record's history as `Type/id#history.cN` |
| `mentions(limit?)` | The comments that mention the person, newest first, for their Home, each checked again now against the record |
| `mentionable(object, prefix?)` | Who may be mentioned in a record's notes, for the `@` suggestions: people who may read it, and agents that could answer the person asking. Only for a person, on a record they may read |
| `erasure_preview(object)` | Everything erasing a person's record would touch, changing nothing (`src/erasure.rs`): the records whose personal values would be blanked, with how many fields and versions of history; the notes, attachments and search entries deleted; how much else goes or loses their name (`words`), and other files that name them, which stay (`named_in`); the frozen records kept by law, each with its retention end; and records a source still fills, whose values an erasure leaves. Only for an eraser: a person who may manage, cleared for the highest level and every compartment, as themselves. Anyone else is refused as for a record that isn't there |
| `start_erasure(object, asked_on, asked_how)` | Asks for an erasure, for an eraser: the day the person asked and how (`email`, `letter`, `in_person`, `form`). It waits in Decisions for a second eraser, due a month after `asked_on` |
| `erasure(object or id)` | A record's erasure requests, or one by number: the preview while it's asked, and whether the reader may decide it; the certificate once done, with what was kept and until when |
| `decide_erasure(id, decision, note?)` | Approves or declines a request, for an eraser who didn't ask it. Approving runs it in one transaction: personal properties blanked on the record, what reaches it, every version of their history and runs' parameters; its notes, unfrozen attachments and search entries deleted, and search built again for what's left; their email, the conversations that read their records, and what runs, signals, tasks and quarantine say of them cleared, and their name taken out of what else was written (`src/erased_words.rs`); frozen records and their PDFs kept; and a certificate on the audit log that counts and addresses what it erased, never a value. Once the last kept record's retention ends, approving the same request erases those too |
| `stop_run(id)` | Stops a run waiting out its undo window, so nothing it would do happens. Only a person, from their own account, who may see the run |
| `agent_record(agent, action?)` | An agent's record on each action it proposed, its room and what's suggested. See [Trust that's earned](#trust-thats-earned) |
| `give_room(agent, action, limits?)` | Lets an agent run one action alone up to a limit, after a clean run, for someone who may manage who isn't the person it works for. See [Trust that's earned](#trust-thats-earned) |
| `take_room(agent, action)` | Ends an agent's room on one action, for someone who may manage or the person it works for |
| `decided(person?, agent?, action?, outcome?, limit?, offset?)` | Decided: every decision no longer waiting, newest first, with who proposed and decided it, what happened to its write and its effect, and each filter's counts. See [Decided](#decided) |
| `value(measure?, agent?)` | A measure against a baseline from before Sepia, and each agent's holdout: what it worked against what it left alone, each figure with its records and the read that gives it again. See [Value](#value) |
| `apps(app?)` | The apps installed in the live model (`src/tools/apps.rs`), from the review it was published with: each one's name, icon, summary, the names its types took, its entries as tabs and the agents it suggests. A table's columns and filters each say their kind, meaning, an enum's values and a link's type. It's read at the reader's clearance: an entry over a type they can't read, a column, filter or sort that reads what they can't, an action they can't run and an agent handling a flag they can't see are left out and not counted, and an app with nothing left isn't listed. An overview entry gives its widgets and quick actions the same way: a widget over a type, measure, path or flag the reader can't read is left out with no trace, the others in its row widen to fill it, and an overview with no widget left isn't there. A calendar entry is there only for someone who may read its date, and gives its late and open marks only to someone who may read them, with the action an empty day opens. A table's `quick_edit` fields each come with the first of the field's own actions the reader may run, its parameter and values, and whether it needs its form (it asks for more than the value, or has to be approved); a field they may not read or change isn't one. Its `queue_mode` names the property to call and the log action, each only if the reader may read or run it |
| `overview(app, entry, period?, filters?)` | One app's overview tab, as `apps` gives it, with each widget read now in the same call: a measure through `analysis`, over the period (`6m`, `12m` or `24m`) where it's placed in time, against the same span before for a number, and month by month for a line; records through `query`, signals through `flags` and the reader's queue through `decisions`. So every number counts only what the reader may read and carries its set. A widget whose read is refused says why on its own. `filters`, each `{type, path, value}`, narrow every widget over that type or a type with a `one` link to it, except a breakdown by that same path, and each says `filtered`; filters on one path are any of their values, and `narrowed` gives each filtered type's records as a set. Each is checked against the reader's clearance and its condition written by the engine; one on a type, path or record they can't read is refused as `bad_filter`, exactly as one on what isn't there |
| `attach(object, name, content_base64, mime_type?)` | Puts a file of up to 25 MB on any record the person may read (`src/tools/attachments.rs`), as `POST /api/records/TYPE/ID/attachments` does from the dossier. It's a document of the document engine, linked to the record as `attachment`, kept at the record's level and its type's compartments whoever puts it there, with its text read by the worker (`sepia-worker extract-file`) where it has some. Its bytes are kept in the store (`sepia.attachment_files`), never on the audit log, which counts them. If the firm files documents and a file store is connected, it's queued for filing (`file_to_drive`). A model working for a person can't call it |
| `attachments(object)` | The files on a record: every document linked to it that the person may read, with whether Sepia keeps its bytes and where filing it stands. A record they can't read is `not_found`, as one that isn't there, and a document above them isn't counted |
| `attachment_file(object, document)` | One file's bytes, as base64, for the dossier's preview and download (`GET /api/records/TYPE/ID/attachments/DOCUMENT`, with `?inline=1` showing a picture or PDF in the page). Only a document linked to that record, readable now with every record it's linked to; anything else is `not_found`, word for word what a missing one gets |
| `drop_file(name, content_base64, type?)` | Keeps a dropped PDF and reads it (`src/tools/pdfs.rs`, `src/paper.rs`), on the list of `type` or on Sources, up to 25 MB. With `id` it reads one again, as `type` if given, or with `draft` drafts a new type from it for someone with Build |
| `dropped_files(type? or id? or gone?)` | The person's own dropped files on a list, or in Uploads; one of them with its fields and pages; or those that are read, with what each became. One the person may not read, or that isn't theirs, is `not_found` and isn't counted |
| `make_from_file(id, params?)` | Accepts a file: runs its type's create action once with what was read and what the person changed, and puts the file on the record. Only a person, from Sepia's own screens |
| `remove_file(id)` | Takes one of the person's own files off for good, with its document, before it's a record |
| `filings()`, `set_filing(folder?, types?)`, `retry_filing(id)` | Filing, on Build's Systems, for whoever may manage: the folder pattern documents are filed under (`{title}`, `{type}` and `{id}` of their record, set per type with `types`, empty for nowhere), what's waiting or failed with why, and trying a failed one again. The outbox worker files each through the connected store's `upload`, which never replaces a file, after 1, 5, 15 and 60 minutes on a failure, and then gives up as `failed` |
| `counts()` | Every count Explore shows, in one read (`src/tools/explore.rs`): how many records of each type the reader may read, Sepia's own types among them, and on how many each flag rule's signal is open, from the signals Sepia keeps, under the same conditions as `flags` |
| `what_changed(visit?)` | What changed since this person was last on Home: signals opened, choices others and agents made, and, if data is their job, what the syncs found. See [What changed since last time](#what-changed-since-last-time) |

## Sepia's own things

Decisions, signals, agents, documents, sources, syncs, boards, investigations and changes to the model are types built into Sepia
(`src/tools/own.rs`), in every model's catalog the same way, marked `builtin`. Nobody reviews or changes their
definitions, and a model can't use their names: the engine won't start on one that does, and says to rename it. They're read with the same tools as a model's types: `read` gives the same seven
parts, `query` lists them with `filter`, `fields`, `sort`, `ids`, `text` and `via`, `spread` counts their values,
`search` finds them by type, `linked` follows their links, `compute` gives a measure and `metric` counts them by any
value. A filter is CEL, the part of it Explore and a model's questions need, worked out on what the reader may already
see (`src/tools/own_cel.rs`). The records behind a set of decisions or signals are a set of their own type, through
`via` with the link `record`.

| Type | One for each | Links | Measures | Who may read it |
|---|---|---|---|---|
| `Decision` | run: what was proposed, what a person decided and why, what happened to the write, and its `effect` once done (`closed`: every signal open on its record then has closed since; `open`; `none`) | `record`, `agent` | `hours_to_decide`; over a set, `approval_rate`, `average_hours_to_decide`, `closed_rate` | Whoever may see the run: its action and its record |
| `Signal` | flag | `record`, `decision` | `days_open`; over a set, `open_count` | Whoever may read its record and everything its rule reads |
| `Agent` | agent, with its known world as `known_types` and `dropped_types`, each discovery on its timeline | `decisions` | `decision_count`, `approved_count`, `declined_count`, `alone_count`, `approval_rate`, `done_count`, `closed_count`, `closed_rate`, `last_proposed_at`, `known_type_count`, `tool_count`, and `by_action` in its measures part, the same for each action it proposed | Whoever is cleared for all of it, and the agent itself at what its session may read. Its measures count only the decisions the reader may see, and its known world only types both the agent and the reader may read now |
| `Source` | source the live model reads | `syncs` | `hours_since_read`, `sync_count`, `rows_in_quarantine`; over a set, `unhealthy_count`, `rows_in_quarantine_total` | Whoever may manage |
| `Sync` | load of the store | `sources` | `type_count`; over a set, `quarantined_total` | Whoever may manage |
| `Document` | document: its kind, format, source, pages, level and when it was added | `about`, the records it's filed on; `mentions`, the records it names; each can lead to several types | over a set, `without_text` | Whoever may read the document and everything it's filed on. See [Documents as records](#documents-as-records) |
| `Board` | board | | | Its owner, and people it's shared with, under the title they may read |
| `Investigation` | case: its question, owner, and how many records, pins and notes the reader may read, with who opened it and each pin and note on its timeline | `records` | | Its owner, and people it's shared with, each counting only what they may read of it. See [Investigations](#investigations) |
| `ModelChange` | onboarding, fix or growth | | `days_open` | Whoever may manage |

A type the reader may not read is `unknown_type`, the same as one that doesn't exist, and a record they may not see is
`not_found`. Nothing hidden is counted: a list, a count, a spread, a measure and a link all work from what the reader
may already see. A reason, a note, a message, an agent's task and a change's goal are someone's words: they come back
as `untrusted_text`, a reason or a note needs its writer's clearance, and none can be filtered, sorted, grouped or
spread by, or cited as a fact. They can't be acted on: `run_action` on one says `sepias_own`, and a waiting decision is
decided with `decide`. Guard tests are in `tests/own.rs`, and the copilot answering "which reminders were declined this
month, and why?" from them is in `tests/reasoning.rs`.

`GET /api/mail` and `POST /api/mail` are a person's mail settings: their address and digest, and for a manager, how mail
is set up, how reading replies is going, and the replies held because they named nothing Sepia sent (`drop_reply`, and
`reply_answers` with the `decision`). See [Email to people](#email-to-people) and
[Replies to mail Sepia sent](#replies-to-mail-sepia-sent).

### Documents as records

A document is listed, counted, filtered, opened and followed like any record (`src/tools/document_records.rs`), read by one
rule: the reader needs the document's level and compartments, and every record it's filed on. One they can't read isn't
listed, counted or in the graph, and opening it says the same as for one that isn't there.

- **`about`** is what somebody, or the folder it came from, filed it on. A record raised above a reader takes its
  documents with it.
- **`mentions`** is what the outbox worker found in its text (`crates/worker/src/mentions.rs`): the records whose number,
  email address or name it gives, with the words and the passage. A name or number that two records of a type share counts
  for neither. A mention shows only to someone who may read both, and never files the document there, so it never hides it.
  Documents are looked through again when their text changes, and all of them for a record that's new or renamed.
- **From any records to their documents:** `via` with the link `Document.about` or `Document.mentions`, and in the graph.
- **`set_document_kind(document, kind)`** says what a document is, as one of the model's `documents: kinds:`. A file whose
  name says exactly one gets it by itself. A kind can raise a document's level and compartments, and never lowers them.
- **`decide_mention(document, object, right)`** says a mention is right or wrong, for a person only. A wrong one is gone for
  everyone, and isn't found again.
- **`mentioned_in(object)`** is the same from the record's side: the newest 50 documents that name it and aren't filed on
  it, each with the line that does.
- **`set_other_name(object, name, remove?)`** says what else a record is called, for a person who may read its title. From
  then on search finds it by that name, documents that use it name it, and it counts when duplicates and matches are
  suggested.

### What documents say

A contract says 21 days, and billing says 30. The outbox worker reads what each document says about the records it's filed
on or names (`src/facts.rs`, `crates/worker/src/facts.rs`, migration 73), and compares it with what they hold.

- **What's read:** labels such as "Payment terms: 21 days" and plain sentences, in English and German, on this machine.
  With a model set for documents in Build's Agents, that reads the rest, if it's cleared for the document and for the properties
  it's asked about. It's told no record's name or value, and a value counts only if its words are in the document.
- **What's kept** (`sepia.facts`): the value, its words, their passage and page, who read it, and the dates it holds from
  and to when the document gives them. When several documents say it of one record, the latest that's in force counts.
- **Never a change by itself.** A value that differs from the record's is a `differs` choice in Decisions, and ones the
  record doesn't have are a `new_values` choice. It goes by itself once the record agrees.
- **Who sees it:** whoever may read the document, everything it's filed on, the record and the property. For anyone else
  there's no choice, no line on the record and no count.
- **`document_says(document, object?)`** is what one document says, or what it says of one record. A record's
  `values` carry `document_says` where one says otherwise.
- **`fact(id)`** is one of them beside what the record holds, with the page it's on.
- **`decide_facts(ids, decision, keep)`** uses the document's value, keeps the record's, or says the document isn't about this record. Only
  a person decides, never a model. Using one runs the model's own action that sets the property, so its checks, its
  approvals and its writeback apply, and the value keeps its source. Where no action sets it, it's changed in its own
  system.
- **What the model has no place for:** once half of a kind's documents say something, and at least three do, it's in Build's
  [gaps](#gaps).

## Investigations

A case on the canvas (`src/tools/cases.rs`, migration 13). Every call is a person's own: a
model working for them reads none of it and keeps none of it.

A case's question is words a person wrote, so it keeps its writer's clearance (migration 27), and a reader cleared for
less gets it withheld, in the case, `investigations`, the case report, the `Investigation` type and `find`, which then
finds the case only by its number. A question kept just as `canvas` seeded it from a record's, signal's or decision's
title is read as that title is instead: it shows to a reader only if they'd be given the same question from it now.
Handing a case on doesn't hand its question the new owner's clearance.

| Tool | What it does |
|---|---|
| `canvas(records?, from?, expand?)` | The records on a canvas at the reader's clearance: each with its title and open signals, its links as counts of what isn't drawn yet, and the links between them. `from` starts one from a record (`object`), a `signal`, a `decision`, a search (`text`) or a `set`, and a record, signal or decision starts with its few-record links drawn. `expand` opens one record's link, up to 25 records, or says how many there are when it's more |
| `investigations()` | The person's cases and those shared with them, each counting only what they may read |
| `investigation(investigation)` | One case: its canvas with where each record sits, what's pinned, its notes, what it was opened from, and who it's shared with if it's theirs |
| `start_case(question, from?, canvas)` | Keeps a new case. What it was opened from is kept as what picks it out, never as what it said |
| `save_case(investigation, question?, canvas?)` | Saves a case's question or canvas, as its owner. A record the owner can't read any more stays on it |
| `paths(from, to, steps?)` | Every record within `steps` of `from` (4 unless asked, 10 at most) that matches `to`, nearest first, each with its chain of records and links (`src/tools/paths.rs`). `to` is a `type`, a `condition` (the name of a yes-or-no value, on every type that has it, or any condition with `type`), or a `signal` (a rule's name, or `true` for any). A step is a link, and a record that only joins two others (its type has just two links, both to one record and required, and nothing links to it), such as a stake between two companies, is passed through as part of one step. A chain doesn't pass through another record of `from`'s type, and a dead end (a record whose type's one link is its own and to one record, and that nothing links to, such as a vessel's positions) isn't visited unless it could be what's asked for. It walks only records and links the reader may read, so its reply is the same as if what's above them weren't there. It visits at most 5,000 records and says where it `stopped`, and returns at most 25 chains and 120 records, counting the rest in `more` |
| `path_targets()` | What `paths` can look for in the reader's model: its yes-or-no values with the types that have them, most shared first, its signals and its types, and a `default`: a value two or more types keep among their key properties, or else any open signal |
| `views(records, from?, to?)` | The canvas's records as a table, a timeline and a map (`src/tools/linked_views.rs`): each with its title, key values, time (its type's `when`, as `at` or `from` and `to`), places (its `place` properties, as latitude and longitude) and the records it links to by its `one` links; what happened `nearby`, records of a type with a time linked from one on the canvas and within the window, up to 40 a link; and `tracks`, a record's linked records with a moment and a place, in time order, thinned evenly past 400 points. The window is `from` and `to`, or the canvas's own times with a little either side, or the month up to the latest thing nearby. A record, time or place the reader can't read isn't returned or counted, a link they can't read isn't followed, and a track holds only points they may read |
| `case_pin(investigation, kind, ...)` | Pins a `record`, a `group` with a `title`, a `chain` (`objects` and the `links` `path` or `paths` gave, each checked to be there, up to 21 records), a `set` as `query` would be asked for it, or an `answer`: one of the person's own copilot answers by `session` and `turn`, read from the conversation as it was kept |
| `case_note(investigation, text, about? or on?)` | A note on records, on a pin's records, or on the case |
| `case_unpin(investigation, item)` | Takes a pin or note off. It stays on the case's timeline |
| `share(investigation, person or team)` | Shares it, the way a list is shared |
| `export(investigation)` | The case report: the case as the exporter reads it, each pin a finding with its notes, the chains, the timeline of the case and its records' signals, and every read numbered, saying whose view it is, and how it ended as its `status` |
| `case_endings(investigation, from?, to?)` | What its owner may end it with (`src/tools/case_ends.rs`): the records on it they may read, each with the actions they may run on it, and the sets pinned to it. With `from`, and `to`, what a pattern from them could watch: each record's numbers, yes-or-no values and values from a list, with what they are now, the links between the two, and whether both have a time |
| `end_case(investigation, how, ...)` | Ends it one more way, as its owner. `signal`: a flag raised by hand, with `severity` and the owner's `message`, on `records` on the case and the records of a pinned `set` as they read it now, up to 50. `action`: `action` proposed on `object`, a record on the case, with `params` and `reason`, through `start_run`, so it waits in Decisions for its approvals; the same `key` gives the same run. `hand_on`: `person` becomes its owner, and whoever handed it on keeps it as a share, with an optional `note`. `rule`: the `watch` a pattern from the case drafted, which `POST /api/manager/watch` sends itself once the change is started. Each is kept in `cases.ended` with who and when |

A board and a dossier export the same way (`src/tools/exports.rs`):

| Call | What it does |
|---|---|
| `export(board, about?)` | The whole board as the exporter reads it now: each widget run again at their clearance through `dashboards::withheld`, the one a board withholds from them withheld and not run, its titles as they may read them, and whose view it is. Each widget's read runs under a savepoint, so one that fails says so and the rest still run |
| `export(object, as_of?)` | A dossier as the exporter reads it: every part of `read`, saying whose view it is |
| `share(object, person or team)` | Shares a dossier as its record's address, by anyone who may read it, in `sepia.shares` with kind `dossier` and `object`. Each sharer sees and stops only their own. With nobody named, it says who they've shared it with. `lists` gives the dossiers shared with the reader as `dossiers`, each read again, and one about a record they can't read left out and not counted |
| `digest(board, person? or remove?)` | Who gets the board's weekly digest, in `sepia.digests`. Anyone may get one of a board they may open, or stop their own, and its owner may send it to someone it's shared with, or stop anyone's |
| `embed(board, level? or stop?)` | Makes an embed of the owner's board for a level no higher than theirs, the lowest if none, in `sepia.embeds` with only its secret's hash, and gives its address once. `stop` stops one |

An embed is opened by `GET /api/embed/SECRET`, which needs no account. It looks the secret's hash up, then reads the
board through `export` as whoever Sepia's own sign-in cookie names, or as the embed's own account (`embed:N`, kind
`embed`, cleared for the lower of its level and its maker's clearance now, no compartments, refused every write), with
the call marked `through: embed:N`. An embed whose maker is disabled opens nothing, as a stopped one doesn't. That
mark is the only way `export` opens a board for someone it isn't shared with, and only the route sets it, after checking
the secret. The host page never names the viewer. `/embed/SECRET` is the only screen served without `frame-ancestors
'none'`.

Links for people outside (`src/public.rs`, `src/tools/public_links.rs`) work the same way. `public_links(object)`,
`send_for_signing(object, days, message?)`, `revoke_public_link(link, why?)`, `public_forms()` and
`set_public_form(app, name, on)` are the inside's calls; the engine queues each email with a blank and the outbox worker
(`crates/worker/src/public.rs`) makes the link's secret or the code as it sends it, keeping only hashes in
`sepia.public_links`. `GET /api/public/sign/SECRET` (and `/document`, `POST /code`, `/confirm`, `/sign`) and
`GET`/`POST /api/public/form/ADDRESS` look the secret or the form up and call as its own actor (`link:N` or `form:N`,
kind `public`, cleared for that page's level and compartments), marked `through: public`. `Engine::call` lets an actor of
kind `public` call only `public_page`, `public_document`, `public_send_code`, `public_confirm`, `public_sign`,
`public_form` and `public_request`, and nobody else call those; each reads only the link's own record or the form's own
action, whatever its arguments say. A code is put on the audit log as "(a code, not kept here)". Every refusal a person
outside may see is said plainly, any other is a 409 that names nothing, and every link that opens nothing is the same
404.

What's kept with a case is read at the level of what it's about, as a comment is. A pinned
record, a note, a set or the copilot's answer about a record the reader can't read leaves no trace, not even as a
count. A group shows the records the reader may read, and a chain the steps up to the first one they can't, which comes
back as `withheld_after`. Their words show only to someone who may read all of what they're about. A note about no
record is read at its writer's clearance when it was written, and an answer at what its reads needed: each type its
conversation read, and every member of those its conversation could read. Guard tests are in `tests/investigate.rs`.

How a case ended is kept as what each way names, never what those records said, except the owner's own words, and is
read again at each reader's clearance. A signal shows the records the reader may read, and its message only if
they may read all of them and are cleared as the owner was. An action shows only if they may see its run, through
`proposal`, and a rule only if they're cleared for what it names. A handed-on note is read at its writer's clearance.
Anything else is `withheld`, and nothing hidden is counted. A record named for any way has to be one the owner may read
and on the case, and one they can't read is refused as if it weren't there. Guard tests are in `tests/case_ends.rs`.

## The decisions queue

`decisions` gathers every choice waiting on one person into one list, from one source for each kind, in
`src/queue.rs`. A later kind is a new source there, and nothing else in the queue changes.

| Kind | Where it comes from | Who's asked |
|---|---|---|
| `approve` | Proposals waiting that this person may decide | Whoever may decide it |
| `handle` | Open work that's theirs, their team's, or nobody's yet, on a record with no proposal waiting, being sent or come back unknown that they may see, and open signals raised by hand or left by a rejected call, as `flags` shows them: only to someone who may read the signal and its record | Its owner, or anyone who may read it while nobody owns it |
| `settle` | Runs whose outcome came back unknown | Any person who may see the run, apart from whoever proposed it, asked for it, or has the agent that did working for them |
| `files` | A record a dropped PDF would make, one choice a file, with what's to look at on it (`src/tools/pdfs.rs`) | Whoever dropped it, and nobody else until it's a record. An action that needs approval waits for that as any other does |
| `data` | Problems with the data, each with its fix: the last sync if it stopped, a source left out of its last sync, and each type's rows in quarantine (`src/health.rs`) | Whoever may manage and has Build on their rail |
| `model_change` | Changes to the model drafted and waiting for review, apart from a fix drafted for a problem with the data, which is that problem's choice | Whoever may manage |
| `grant` | Someone asking for access to a record | Whoever may manage |
| `duplicate` | Open possible duplicates the worker suggested (`src/tools/duplicates.rs`), whose two records the reader may read, scored from only the matches on properties they may read. One that scores too low for them isn't there | Anyone who may read both records |
| `erasure` | Erasure requests asked by someone else, waiting for a second manager (`src/erasure.rs`), due a month after the person asked; and a finished erasure whose last frozen record's retention has ended (`phase: kept`) | Whoever may manage, cleared for the highest level and every compartment, as themselves, never the one who asked |

Beside the choices, `going_ahead_soon` lists the runs waiting out their undo window that the reader may see, so
may stop, soonest first. They wait on nobody's choice, so they aren't choices and aren't counted.

Every source reads through the guard, as the person asking, so a choice about a record they can't read never
reaches the queue, and isn't counted in `total` or in any kind's count in `kinds`. What's at stake is read the same
way, and only from what the model declares:
- **the signal:** the most severe open signal on the choice's record that the reader may see;
- **the amount:** the largest money parameter of the action, or else the first money value among the record type's
  key properties that the reader may read. `amount_from` says which.

The order is one rule for every model: what's late first, then the more severe signal, then the bigger amount,
ranked within its own currency, since two currencies can't be compared, then what's due sooner, then what's waited
longest. `kind` narrows the list, and the counts stay those of the whole queue. `limit: 0` gives only the counts.

The screen reads the queue by what to do (`src/queue/groups.rs`), so 247 late order lines are one row, "Ask supplier
for date". `groups: true` gives `groups`, in the order to approve, to do and to check, each with how many it holds, the
amounts by currency, its signals with the most severe first, and who it's from when that's one person or agent:

| Group | What's in it |
|---|---|
| `approve/Type.action` | Proposals to run one action on one type |
| `do/Type.action` | Records with a signal that suggests the action, if the reader may run it. A record counts once, however many signals it has |
| `signal/Type.rule` | Records with a signal that suggests nothing the reader can do |
| `do/tasks` | What people raised or opened by hand |
| `approve/<kind>`, `check/<kind>` | Every other kind |

`group: KEY` gives one in full: its `choices`, or for records, each with its signals and work, and the `columns` that
tell them apart, up to four the reader may read: a linked record's name in the action's `context`, what the commonest
signal's `when` names, the context and key properties, and last the signal's `value`. `choice: KEY` says which group a
choice is `in_group`, and null for one that isn't waiting on the reader, hidden or not. Groups are made from the queue
the reader already has, so none counts or names a record they can't read.

## The decision view

`decision`, in `src/tools/decision.rs`, is what a person needs to decide one run, in one read, so the screen never
goes looking. Give `id`, or `object` as `Decision/id`. It's a person's: an agent, or a model working for a person,
reads the run with `proposal`.

| Part | What it holds |
|---|---|
| `decision` | The run as `proposal` shows it, without its reason and evidence, which `why` holds |
| `proposed` | Each `set` the action makes, with the value `before` as the reader reads it now and the value `after`: a parameter, a literal, or `when_done`, `from_answer` or `worked_out` where it isn't known yet. What it links, makes, and sends to which system, with each value it sends read now at the reader's clearance |
| `why` | The reason, each number it cites with the value's name and the record it's about, the records the agent read with their parts and `read_at`, and the signals open on the record |
| `context` | The action's `context`, read on the record now, the same as `prepare_action` |
| `impact` | The money involved (the largest money parameter, or the record's first key money value), other records its parameters name, `undo`, the system it calls, who has approved, how many more must, and whether the reader may decide it and why not. And what else is open on the record |
| `before` | The record's history without this run, and how earlier decisions on the same action went (`similar`) and from the same proposer (`by_proposer`), counting only those the reader may see |

It reads through the guard as the person. A run on a record they can't read is refused in the same words as one that
doesn't exist. The reason and evidence need the clearance of whoever wrote them, as everywhere a run shows. On top of
that, a number read from a record the reader can't read now is withheld, and so is the reason that holds it, and a
record the agent read that they can't read now isn't named or counted. Guard tests are in `tests/decision.rs`.

## Possible duplicates, and undoing a merge

The worker suggests two records of one type that look like one, after each sync and without a model (see the operations guide's
"How rows become one record"). `src/tools/duplicates.rs` reads and decides them, as a person:

| Tool | What it does |
|---|---|
| `duplicate` | One suggestion, by `id`: what matched (`reasons`) and the score from those, the two records side by side (`records`, with values, where each came from, linked records and Sepia's own signals and proposals counted), each property's two values in `compare`, and what merging does (`merge`: the older record it keeps, what it takes from the other, the links that move, and the clearance the merged record needs) |
| `decide_duplicate` | `merge` folds the two through `sepia_schema::merges::fold`, as the sync does, and works levels out again. `reject` is remembered, so the pair is never suggested again. A `note` is kept |
| `undo_merge` | Splits the record named in `merged` off `object` again, through `sepia_schema::merges::split`: its row, source rows and links come back, the values its rows gave are taken off the other, the old ID is its own, both levels are worked out again, and the two stay apart. It works for any merge in `sepia.merges`. `links_restored` counts only the links the person may read, and the records at both ends |

A suggestion shows only to someone who may read both records. A match on a property they can't read isn't shown, and
the score leaves it out, so a suggestion that only a hidden value makes isn't there at all, nor counted. Its values
are read as `select_one` reads them, so one they can't read is withheld and never said to be the same or not. A merge
keeps the folded record's level in `sepia.merges.level`, which the merged record never drops below, and the merged
record's history says who merged it. Undoing one names the other record in the history only to a reader who may read
it. Only a person confirms, rejects or undoes: an agent is refused, and the copilot only reads. `read` gives a record's
`identity.merges`, with who and when and whether the reader may undo each, and a `merged_from` event in its history
carries `undo` while the merge stands. Guard tests are in `tests/duplicates.rs`.

## Batches

`src/batch.rs` is batches: alike decisions decided together. `batches` reads the person's queue, the
approvals they may decide in the queue's order, and groups them by the action and the type it runs on. Three or more
make a batch, which holds at most 100, with its totals in each currency, who proposed how many, the action's `undo` and
the system it calls, and three `samples` to check in full with `decision`: the most at stake, the least, and one
between. Because it's read from the queue, a batch never holds or counts a decision on a record the person can't read,
one they proposed, or one they've decided.

`decide_batch` is taken before the transaction in `Engine::call`: it makes one `decide` call for each of `ids`, each
with its own transaction and its own audit line, which names the batch in its args. Each is refused or done on its own
terms, so the answer says what came of each, and one on a record the person can't read is refused in the same words as
one that doesn't exist. Then the batch itself is logged. It's a person's: an agent, or a model working for a person,
is refused. Guard tests are in `tests/batch.rs`.

## Decided

`decided`, in `src/tools/decided.rs`, is Decided: a view over the built-in `Decision` type, of every
decision no longer waiting, newest first by when it last moved. Each has who proposed it and why (`reason`), who decided
it and what they said (`decided`, each with its `note`), `outcome` (approved, declined, withdrawn, or `not_needed` when
it went ahead on its own), and `write`: its `state` (done, rejected, unknown, not_done, pending, declined, withdrawn),
when it finished, and what the other system said. Once its write is done it has an `effect`: the signals open on its
record when it was done, each with when it closed and how many days after, and `known` once all have closed.

`person` (who proposed or decided it), `agent` (which proposed it), `action` (`Type.action`, or a bare action's name)
and `outcome` filter it, and `filters` counts each one's values among what the other filters leave. Decisions come from
the same loader as `query` on `Decision`, and signals from the same loader as `query` on `Signal`, so nothing about a
record the reader can't read, or a rule whose reads they can't see, is listed or counted, and a reason or a note needs
its writer's clearance. Guard tests are in `tests/decided.rs`. It reads the newest 2,000 decisions the reader may see,
and says `more` past them.

## Trust that's earned

`agent_record`, in `src/tools/trust.rs`, is an agent's record on each action it proposed, read
from the same loader as Decided, so it counts only decisions the reader may see, and a decider's note in `declines`
needs its writer's clearance. The reader must be cleared for all of the agent, or it looks like no agent at all. Each
action has its counts (`decision_count`, `approved_count`, `declined_count`, `alone_count`, `waiting_count`), the
`approval_rate` among those a person decided, its writes' `outcomes`, its `effect` (how many done writes saw every
signal on their record close since), its `run` (how many in a row a person approved with no write refused or not done),
its current `room`, and a `suggestion`.

After a clean run of `CLEAN_RUN` (10), it suggests room up to the most a person approved in the run, in each currency,
from the action's money parameters as each decision shows them, or else its record's key money value, the same rule as
the queue's. An amount the reader can't read never sets a limit. An action with no amount is suggested alone within the
agent's daily limit, and is `blocked` until it has one. Nothing is suggested that the agent's room already covers.

`give_room` takes the suggestion, or lower `limits`, never more, and only from someone who may manage and isn't the
person the agent works for, since they never count as eyes on what it proposes. Room is given for the agent as it is,
so a change by the person it works for that lets it do more alone ends all its room (`agents::update`): a higher daily
limit or none, a new task, trigger or endpoint, or a holdout made smaller or ended. The reply says so in `room_ended`.
Making an agent and changing one are on the audit log as `agents.create` and `agents.update`, refusals too. It works the record out again at the
giver's clearance, so a decline they can read and a clerk can't still breaks the run. It ends any room the agent had on
that action and keeps it in `sepia.agent_room`, with the decisions it was given on. `take_room` ends it, for whoever may
manage or the person the agent works for. Both are calls, so both are in the audit log.

In `start_run` and `prepare_action`, an internal agent's run that needs eyes is checked against its room: each money
parameter given must be within a limit in its currency, or for a record's key value, the room's limits become a
condition worked out on the full data, as an `eyes` case is. Within it, eyes are `0` and the run keeps `room_id`; the
daily limit still applies on top. Tests are in `tests/trust.rs`, with guard tests that a clerk's view counts nothing on
a record raised above them and withholds a note written above them.

## What changed since last time

`what_changed`, in `src/home.rs`, is Home's "since you were last here". Each part reads through the guard as the
person, with the same conditions as the call that lists that thing in full, so nothing is listed or counted that it
wouldn't show:

| Part | What's in it | Seen only when |
|---|---|---|
| `signals` | Signals opened since and still open, grouped by type, rule and severity, the most severe first | `flags` would show them: a record they may read, a rule whose reads they may see |
| `decided` | Proposals approved or declined by someone else, actions someone else ran that needed no approval, and work someone else handled or set aside, grouped by who did what to which type, newest first | `proposal` would show the run, or `work` the item. A note or title is shown only to readers cleared as high as its writer |
| `data` | When the last sync ran, the sources that failed since, and the rows waiting in quarantine, with how many are new | They may manage and their rail shows Build. It never has a source's message or a failed row's values |
| `earlier` | The signals and decisions of the last seven days, only when there are none since the last visit | The same as `signals` and `decided` |

Each group has its `count`, the `ids` of up to 100 of its records to open as a set, and the first three `records`
with their titles. A group of one also says which `run` or `work` it was, and what its maker wrote, as `said`.

`visit: true` records the call as a visit to Home, in `sepia.visits`, so it's a write: a model working for a person
can read what changed but can't record a visit. Opens less than an hour apart are one visit, and `since` is when the
visit before ended. A first visit looks back a day, with `first_visit: true`.

## Changes to the model

`src/tools/changes.rs` is change requests, as `changes` and `change`, tools for screens that agents
aren't offered, for a person, as themselves, with Build on their rail (`not_a_model_manager` otherwise). `changes` lists
what's being drafted or waits for review, with how it started, who started it, and how many of the parts the reader may
review are reviewed, and the published versions from `sepia.model_releases`, newest first, saying which is live.
`change` with `name` gives one: its title, the words it was described in, how it started, where it has got to, what
Sepia drafted, each part with its plain diff (`lines`, each `+`, `-` or `~`, with where a new value comes from, and a
new field's `field`: its name in words, its kind and how many values a choice has, and a new link's, rule's or
worked-out value's `member`), the part as written in the draft and
live, its review, whether bringing it back in a rollback widens who sees it, and what the trial loaded of it; the change
on the map; its history; whether it's published, live, and whether the store has followed; whether it was rolled back;
and whether it can be rolled back, to which version. The map is every type the reader may read, or in a model of more
than 40 types those the change touches and what they link to. `joined` is what people added to it after it started:
the sources, who and when, `open` until it's drafted, and their words only for a reader cleared for what that person was.

`touches` is what the change touches (in `src/tools/changes/impact.rs`), from the parts the reader may
read, and null until it's drafted, compiles and changes something the reader may read. `measures`, `rules` and `actions`
are those of the live model that read what changes, through any number of its measures, each with what it reads.
`boards` are anyone's boards with the charts that read it, `lists` anyone's lists, and `agents` the agents whose trigger
or room names it. `breaks` is each chart, list and agent that names something the change takes out, has a condition that
no longer checks against the draft, or would no longer be cleared for what it handles, with why. `sees` is each type and
part whose clearance changes, with what it needed and needs, and how many people would see it more or less; `more` and
`less` count the people. A board whose title is above the reader, a chart, list or agent they can't read, and a measure,
rule or action above them aren't named or counted, and are in the audit log's withheld. People are counted, never named,
and every level and compartment named is one the reader is cleared for. `above` says whether something the reader can't
read would break too, found by reading the whole change for someone cleared for everything and comparing what breaks;
it's a yes or no, with no name or count. While it's yes, the manager refuses their `publish` with `breaks_above_you`,
and a rollback they start doesn't publish at once. Guard tests are in `tests/impact.rs`.

A change started from gaps (see [Gaps](#gaps)) says `how: "gap"`, and `gaps` says how many reports it answers and
who made them, of those the reader may see.

A part is compared with the live model the change started from, and shown only to someone cleared for all of it in both:
a type's read and each of its members', an action's run, and every kind of document for what the types share. A part
they can't read isn't shown or counted, its approvals aren't in the history, and a type it touches isn't drawn on the
map. A change none of whose parts they can read is `not_found`, and isn't listed. The words a person described a change
in are read at that person's clearance, kept when they started it, and a change from Sepia or the command line is read
at the highest level. What Sepia wrote about its draft and what it guessed, what stopped a step, a fix's reasons and
what the trial put in quarantine can quote a source, so they're only for whoever is cleared for everything, and so are
the trial's counts of records, which count raised ones too. The store
keeps a change's profile beside it, and nothing here reads it.

The steps go through the manager, `POST /api/manager/onboardings/NAME`, for whoever has Build: `approve` takes only
parts the person may read, and without parts approves those; `draft` with `allow_samples`, or with another `endpoint`,
needs someone cleared for everything. `POST /api/manager/onboardings` with `roll_back` (the version before the latest)
and an optional `reason` starts a rollback, and publishes it at once when nothing in it widens who sees something.

## Gaps

`src/tools/gaps.rs` is gaps. `report_gap(kind, type?, name?, what, why, object?)` is in everyone's
core: an agent, the copilot (the one write it may make, since it changes nothing of the firm's) and an MCP client say
what they needed and couldn't find, as a `link`, `value`, `measure`, `action`, `type` or `other`. The type and record it
names must be ones the reporter may read, and the name is lower_snake_case. It's kept in `sepia.gaps` (migration 17) at
the reporter's clearance, as the copilot's session or an agent's capped clearance holds it. Gaps of the same kind, on the
same type, with the same name are one group (`key`, such as `measure:Supplier:usual_lead_time_days`), and the same
reporter saying it again at the same clearance counts in `times`. In Sepia's loop its words are held to an answer's
rules, so numbers are cited, and it counts towards what a session may change. A preview says it would report it.

`gaps(key?)` and `set_gap_aside(key)` are for a person, as themselves, with Build on their rail (`not_a_model_manager`
otherwise). A gap is shown and counted only to someone whose clearance covers its reporter's, and who may read the type
and the record it names now. The rest are in the audit line's withheld and nowhere else, so asking for a hidden group
by its key reads like one that isn't there. Each open group has its title (`Add a measure on Supplier: usual lead time
days`), how many reports, who made them, when, the latest five with what and why as untrusted text, the records named,
and `draft`: Sepia's words for the change, written for the model set for modelling. A gap whose reporter read above
that model's level leaves its words and name out, and is counted in `left_out`. A group a change was started from is
listed apart, with the change and its state.

`POST /api/manager/onboardings` with `gap` (a group's key) and an optional `more` in the person's words starts a change
from the live model, named `gap_N`, as `grow` does, for whoever has Build. Its goal is the draft as that person may see
it, and the worker keeps the highest level its words came from (`--goal-level`, `seed.wanted_level`). Drafting it with
a model cleared for less is refused, so changing the model set for modelling later can't send it the words. The gaps it
answers then point to it.

## Watch

`src/tools/watch.rs` is Watch, the fourth move, and watching a number. `watch(about, ...)` is a
person's, and drafts a rule from what they watch, with no model, so it works where none is set:

- `about: "record"`, with `object`, a `value` of it, and `changes: true` or `above`/`below`: a flag on the record's type
  whose `when` names the record with `record("Type/id")`, and either differs from the value read now, as the person may
  read it, or compares with the line (a money value with `money(n, currency)`, in its own currency).
- `about: "set"`, with `type` and a `filter` or `ids`: a flag on each record the list's conditions or the records picked
  hold, now or later.
- `about: "number"`, with `measure` (Type.function), `above` or `below`, and any `filter`, `by`, one `group` of it, or
  `within_days` with `dated_by` for a rolling window: a threshold (`kind: threshold`).
- `about: "pattern"`, from the person's own case, with `investigation`, `from`, a record on it, and `values`,
  each `{ value, above | below | is }`, and optionally `to`, a record on it linked to `from` within three steps, with
  `then`, conditions on it, and `within_days`, how soon after `from` starts it starts, from both types' `when`: a flag on
  `from`'s type that follows the shortest chain between them (`exists` over a link to many), named `case_N_pattern`. It
  names no record, so it watches every record like the one the case found. Sent with `investigation`, `POST
  /api/manager/watch` ends the case with it once its change is started.

What it names is read as the person, through the guard: a record they may read, a value and a condition on what they
may read, and a group of the breakdown that holds a record they may read. A condition can't name a record by hand. The
rule takes an entry under `security.rules` at the person's clearance, since what it names came from what they read, so
it, its signals and its change show only to readers cleared as they are. It comes back with the rule's name, its
definition, its entry and what it says in Sepia's words, such as "Tell me when a segment's days to get paid goes above
55 days.". `watches()` lists the person's own, newest first, with whether each is drafted, published or live.

`POST /api/manager/watch` calls `watch` through `Engine::call`, so it's on the record, checks that the rule compiles
with the live model and needs nothing the person isn't cleared for, and starts the change with the worker's `onboard
start NAME --from LIVE --watch JSON`, named `watch_N`. It's drafted at once, with nothing to try, since a rule loads
nothing, and is started by the person, at the rule's clearance. Its rule quotes what the sources hold (a record's id,
a value, a group's key), so the change counts as written from values, and so does the model it publishes: a later
change drafted from it goes only to a model cleared for values, or one a person lets see them. It's kept in `sepia.watches` (migration 19). The change
says `how: "watch"`, and it's reviewed and published like any other.

A threshold is worked out in `sepia_actions::flags::refresh`, at a full refresh, at the rule's own requirement: only
records at or below it, and links into a record above it lead nowhere, so a group is never a record above it. Each group
past the line keeps one open flag, on the rule's type with an id of `~` and the group's key as JSON (`~"key_accounts"`,
or `~` for the whole), its value, line, group and how many records it counted in `evidence`, refreshed each time, and it
closes once the value is back, worked out the same way. Its work goes to the routing in Settings, then to whoever
watched, then to an agent that handles the rule. `work` shows it with `group`: the measure, the key, the value, the line
and the records as a list's `filter`, and `rule_reach` lets a reader see it when they're cleared for the rule, with no
record of it to reach. Settings' routing lists thresholds beside flags.

The model map leaves out a rule above the reader without counting it, since a rule kept at a watcher's clearance would
say someone above them is watching.

## Value

`src/tools/value.rs` is value: what an agent achieved, measured against what it
left alone, and a measure against before Sepia. Three parts:

- **What's at stake on a signal:** a flag rule may say `value:`, a number worked out on its record, such as an
  invoice's `outstanding`. Its reads are its own, and the compiled model gives it a
  requirement of its own (`value.requires`): the rule's and everything the value reads. `rule_values` reads it on each
  signal the reader sees, even one seen through the path that explains it rather than the whole rule, where they may
  read everything the value reads, and never through a link into a record above them. A signal they don't see adds
  nothing. `flags` gives each signal's `value`, and with
  `counts`, each rule's `value` summed (one number, or money in each currency) and how many it `valued`. `decisions`
  ranks a signal's work by it, as `amount_from: "Type.rule"`, before a record's key money. The model map shows the
  expression to whoever may read the value. Someone who can't read the value sees the signal without it: it isn't shown,
  summed or ranked by for them.
- **A holdout:** an agent's `holdout` setting, `{share, measure}`, is the share of its items it leaves alone, above 0 and
  at most half, and the measure its value is judged by. It's set with `holdout` on `POST /api/agents` and
  `/api/agents/ID`, by the person it works for, `null` ends it, and its page shows it. Its model never sees it. The first
  time the agent meets an item while it has one (a flag its trigger takes, a record its schedule or changes find, or work
  it owns), the item falls in one group or the other at random and that's kept in `sepia.holdouts` (migration 20), with
  the share and when it was chosen. A record stays in its first group whichever of its signals comes later. A held-out
  item gets nothing from the agent: no session, and no action, since `run_action` refuses it with `left_to_people`
  however the agent came to it. Its piece of work is let go to nobody, with a note on its
  thread saying it's held out, so it waits in Decisions for whoever may handle it, as it would if no agent handled its
  rule. Routing and a watcher come before an agent, so neither would have had it. That's what makes the difference the
  agent's effect: the held-out group gets what it would have got without the agent, people included.
- **A baseline:** the measure over the records its type's own date places before Sepia first read the source (the
  first sync), up to a year before, against the same measure since. The date is the one the measure goes over time by,
  as in `analysis`, so for days to get paid it's the day each invoice was paid. A type with no date of its own says so.

`value(measure?, agent?)` gives, for a measure, or for each agent's own, its `baseline` (`before` and `since`) and, for
each agent with a holdout or items chosen under one, `worked` and `held_out`: the measure over each group, how many
records, the records themselves (up to 500, then `more`), what's still `at_stake` on them under each rule's value, and
the `effect`, worked less held out. Every figure has `read`, the call and part that give it again, and the baseline's a
`set` too. Everything is worked out at the reader's clearance, as `analysis` works out a measure: a record above them isn't
counted in either group, the baseline or a sum, and a holdout row counts only if its own need is covered and its signal
is one they could see. An agent's measure on a type they can't read is left out uncounted, and asked for by name, it's
refused like one that isn't there. Home shows each agent's figures, and `analysis` can compare with a baseline from
before Sepia and a holdout. Tests are the `value` suite.

## The model map

`src/tools/model.rs` is Build's model map, as `model_map`, a tool for screens that agents aren't
offered. With no arguments it gives every type, with its meaning, how many records the reader may read, how many of
each kind of part they may read and how many they can't, and the sources it's read from; the links between types the
reader may read; and the sources those types come from, by name and connector. With `type`, it gives one type: its
plain reading, its sources (system, table, whether it's a query, and its key), each value with its bindings (column, or
the SQL it's worked out with, a map of codes, a currency) and the actions that write it, its measures and what they
read, its links in both directions with the columns they're read from, its rules, its actions (who may take them, who
approves, what they read first, what goes to which system, what they write afterwards and whether they can be undone),
the questions it was written to answer, and the matrix: a column for each clearance a part needs, naming the parts the
reader may read and counting the rest, and a row for each level alone or with each set of compartments the parts or
people hold, saying which columns it sees, how many people are cleared so, and whether the reader is.

The plain reading is a list of sentences put together from the model's meanings, its bindings and its security, with
no model, so it reads the same every time. A table or column name from a source is in `backticks`.

Only a person, as themselves, with Build on their rail may read it (`not_a_model_manager` otherwise, on the record like
every refusal). It's read at their own clearance. A type they can't read is only `{ name, withheld, needs }`: no
meaning, count, parts, links or sources, and a source only such a type reads isn't named. A part they can't read is
only counted in `withheld`, by kind and by what it needs, and never named, so its binding isn't shown. The audit line
lists what was withheld. A binding names its system, table and column, never a login, which is only ever in the
environment.

## Data health

`src/health.rs` is whether the data can be trusted right now. `data_health` gives it in one line, for
Build: how many sources read cleanly at their last sync, when the store last synced, how many rows wait in quarantine,
how many problems wait in Decisions and how many of their fixes are ready to review. It's measures over the built-in
`Source` type, so Explore gives the same numbers.

Each problem is a choice of kind `data` in the queue, with `problem` saying which: `sync_failed` (the last sync to
finish stopped), `source_left_out` (a source its last sync couldn't read, or that changed shape; one the failed sync
tried is that problem, not another) or `quarantined` (one type's rows waiting, one problem however many), or `transform_held` (a staged transform of the
last sync that was held by its own check, drift or SQL, one problem a step; a step held only because one before it was
is that one's problem). What a source
said and a row's reasons come back as `untrusted_text`, since they can quote what the source holds. Its `fix` is one of:

- a change to the model, `by: model`, for anything but a source that couldn't be reached or read: the change's name and
  state once it's started, with the worker's last step on it, or `waiting_for` a model set for modelling, or the next
  minute. A change counts for a quarantine problem only if it started after the oldest row now waiting arrived.
- what to check, `by: source`, for a source that couldn't be reached or read: the environment variable its login is
  set in, and whether it's set, never the login.

## Sources

`src/sources.rs` is connecting a source from the browser, and `sources` (`src/tools/sources.rs`) reads
each source on one line, for whoever may manage and has Build on their rail. Each line has the source's `state`
(`healthy`, `failed`, `no_login` or `not_read_yet`), its `schedule`, when it was last read and how many rows it gave,
its tables, its last ten syncs in `history` (`read`, `failed` or `not_due`), its `login` as the variable's name,
whether a login is set, whether one is sealed, and which is used (`env` wins), and its last `check`. `connect` says
what Build's Connect can offer here: sealing logins, signing in with Salesforce, and choosing a folder. A failed source's `problem` is what went wrong by its kind and what to check,
from the worker's own fix: what a sync said can quote a row or a login, so it isn't passed on. `adding` lists the
sources open changes are adding, each with its change, and `connectors` the connectors a source can be added with.

`POST /api/manager/sources/check` checks one, before it's connected or again after: its login is set, then
`sepia-worker check-source` asks its connector whether it answers and how many tables it has. It says which of a few
known things went wrong, such as `login_missing`, `no_answer`, `needs_https` or `cannot_list`, each with a fix in
Sepia's words, and never what the connector said. Each check is kept in `sepia.source_checks`. A `rest` source's
`entities` are checked part by part and written again as its profile, with no operations, at the model's lowest
level, so a person can't add headers, another address or a write. `{"grow": "...", "sources": [...]}` takes the same
settings, refuses a source whose login isn't set, keeps the profile with the change, which reads its sources with its
profiles, and gives the source the schedule it was connected with. Only someone who may manage and has Build adds,
checks or reschedules a source, and the entities a person typed aren't in the audit log. Guard tests are in
`tests/sources.rs`, and the worker's `connect` suite checks every connector against the real worker, the fake supplier
for `rest`, and logins the source refuses.

`src/connectors.rs` is the connector registry: each connector's manifest (what it reads, its login's shape,
whether it reads a source's tables, the capabilities it meets, its verbs from `VERBS`) and Connect's board (each
system's id, name, logo or glyph, kind, size, connector, preset, source, app and login fields). `READERS`, `PRESETS`, the
app sources in `sources` and the worker's readers all come from it. The `connectors` tool gives the whole registry to
any person, since nothing in it is secret, and `sources` gives the board as `systems`; both are on the audit log. Its
tests check every system and manifest is whole, that each logo is in `app/public/logos`, and that every login label has
German in `app/src/i18n/de`; the worker's `connect` suite checks each Python connector speaks the verbs its manifest
says.

`src/peers.rs` pins a private host per source. `POST /api/manager/sources/peer` takes `{name, host, port}`, or
`host: null` to unpin, for whoever may manage sources and never an agent, on the audit log as `manager.source.pin` or
`manager.source.unpin`, into `sepia.private_peers`. A pin is refused unless it's a private address, or a name that
resolves only to private ones (`sepia_gateway::hosts::pin_refused`). With `SEPIA_PROD=1`, `hosts::source_refused` lets a
source reach a private address only at exactly its own pin, and never a metadata service; a login typed in Connect is
checked against it before anything is sealed (`private_not_pinned`), and each source's line shows its `peer`.

`src/logins.rs` is a login given in Build's Connect. `POST /api/manager/sources/login` takes a login
typed for a source, writes it as its connector reads it, checks it with the worker, and only if the source answers seals
it (`sepia_gateway::sealed`, ChaCha20-Poly1305 from `ring`, keyed by `SEPIA_SECRETS_KEY` and bound to the source and
connector) into `sepia.source_logins`. The engine never opens a sealed login: the worker does (`crates/worker/src/logins.rs`), when it starts a
connector, and passes it as `SEPIA_SOURCE_<SOURCE>_DSN`, unless that's set, which wins. A login goes only to its own
system: a Salesforce address and code only to `*.salesforce.com`, any address only over https unless it's on this
machine and `SEPIA_ALLOW_LOCAL_SERVICES=1`, and a folder only inside `SEPIA_FILES_ROOT`. The record of each step names
the source and connector, never the login. Only someone who may manage and has Build gives, checks or replaces one.

`src/signing_in.rs` signs in with Salesforce, Google or Microsoft instead: OAuth's web-server flow with PKCE, offered once
Sepia's app there is set (`SEPIA_KEY_GOOGLE_CLIENT_ID` and the like, `sign_in` on each system in `sources`).
`POST /api/manager/sources/sign-in` starts it, asking only for what that source needs, and
`GET /api/manager/sources/<system>/callback` finishes it, once, within minutes, and only for the person who started it. The
new login is checked with its first access token, and what's sealed is the refresh token. The connectors renew with it, and the
worker seals the new one when Microsoft gives one. A browser leaves Sepia's `SameSite=Strict` cookie out when another site
sends it back, so the server first answers with a page that only comes back to the same address, and the sign-in is finished on that second
request, signed in. The first setup does it in a tab of its own (`/signed-in`), since what was dropped there is only on the page.

Only whoever may manage and has Build on their rail is given any of it, because a failed row can hold anything a
source does. Everyone else's queue has none and counts none, and `data_health` refuses them. Read through mail, or for
a model, at a capped clearance, nobody may manage, so it has none either.

`manager::draft_fixes`, which the server calls every minute after the schedule, drafts the fixes as Sepia: it starts a
fix from the live model for each problem a change to the model can fix that has none yet (two at a time, the oldest
first), and drafts each fix it started once its profile is done. Each step is a pipeline run started by `sepia`. A draft
is started once, whatever came of it, so one that couldn't go on isn't sent to a model again every minute, and an
abandoned fix isn't redrafted. The draft never passes `--allow-samples`, since only a person can let a model see values,
so a model not cleared for values gets what failed by its shape, as the worker's `task_for_a_model` words it. Nothing
happens until a model is set for modelling.

## Email to people

`src/mail.rs` sends each person who asks a daily digest of their decisions queue. A manager names the mail system in
Settings (`POST /api/mail` with `set_config`, or `sepia-engine mail setup MODEL_DIR --system mail --app-url URL`): a
profile in the model's `connectors` folder with a `send` operation taking `to`, `subject` and `text`. Settings never hold
the mail server's login, which the outbox worker reads from `SEPIA_SOURCE_<SYSTEM>_DSN`. A person gives their address and
turns the digest on (`me`, or a manager's `person`, or `sepia-engine person mail MODEL_DIR ID --address A --digest on`).

- **Read as them.** After the hour settings name, in UTC, `http` (or `sepia-engine mail MODEL_DIR`) reads each one's
  `decisions` through `Engine::call`, as that person, at their clearance capped at the mail system's level, because what's
  in it leaves Sepia. The audit log has the call, `through: mail`. A choice about a record they can't read at that
  clearance isn't in the digest and isn't counted in it. As with a model's endpoint, its compartments are only those the
  mail setup names (`compartments`, none unless a manager names them). An address can be any, the person's own private
  one too, which is why what goes there is capped and each change of address is on the audit log.
- **Once.** A day's digest is a row of `sepia.mail_messages` with a unique key, kept with the clearance it was read at.
  With nothing waiting, nothing is sent, and the day is noted so it isn't read again.
- **Checked before it goes.** The outbox worker sends it through the mail connector only if its reader is still a
  person cleared for that clearance, still wants the digest, and still has that address. Each attempt is in the audit
  log before it leaves. One whose answer never came is `unknown`, and never sent again.

**A board's weekly digest** goes to each person `digest` names who has an address, in the first round past the
hour each ISO week, keyed `board-N-week` so it's queued once. It's `export` with `board`, read as that person through
mail, at their clearance capped at the mail system's, never as whoever set it up: two people get the same board with
each their own numbers, and a widget withheld from one is named as withheld and not read. It's a row of
`sepia.mail_messages` with kind `board`, and the outbox worker sends it only while `sepia.digests` still names them, with
the same checks as a day's digest.

A digest of Home's briefing by email comes later.

## Replies to mail Sepia sent

The outbox worker reads replies from the mail system and puts each on the decision whose message it names
(`crates/worker/src/inbox.rs`, and [Mail](../../docs/operations.md#mail)). `src/tools/replies.rs` gives them to the reads where that
decision shows:

- **Where.** On the record's timeline, as a `reply` event at `Type/id#history.rRUN.replyN`, so a person's dossier, an
  agent's `read` and the decision view's "before" have it; on the decision itself, as `answers` in `proposal`, `decision`
  and Decided, and as `Decision`'s `replies` and `answered_at` and its history, so `query` on `Decision` with
  `replies > 0` lists the decisions that got an answer.
- **At the work's level.** A reply is read only through a decision `run_visible` lets the reader see, which needs its
  action and its record. Anyone who can't read the decision isn't told a reply exists, not in a timeline, a list, a count
  or `replies`. A record raised above the reader takes its replies with it. An agent or the copilot reads them at its
  model's capped clearance, so a reply's text reaches a model only when the model is cleared for the record.
- **As an outsider's words.** Its subject and text come back as `untrusted_text`, without what it quoted, and say if
  they were cut short or had attachments that weren't read.
- **The sender's address** may be the record's contact details, so it shows only to a reader cleared for what the
  action's `to` was read from, and is withheld otherwise. With it, `from_someone_else` says the reply didn't come from
  the address the message went to.
- **Held.** A reply that names nothing Sepia sent is kept at the mail system's level and shown only in mail settings, to
  someone who may manage and is cleared that high. `reply_answers` puts it on a decision they may see that sent mail
  through the same system. Both are in the audit log, as `mail.drop_reply` and `mail.reply_answers`.

## Mail kept as threads

An app can keep a mailbox as threads: a type Sepia owns that is
the language's standard `Threadable` (`subject`, `correspondent`, `state`, `first_message_at`, `last_message_at`,
`message_count` and `last_message_id`, checked by `sepia_schema::apps::thread_problems`) whose actions call a mail system. The outbox worker fills
it; the engine only reads it:

- **The record** is read like any other, at its level, which is raised from what it links to, so a thread linked to a
  client only some may read is listed, counted and opened only by them, and its flag only shows to them.
- **Its messages** are read with `thread`, never with `read`, and each message's subject and text are an outsider's
  words, marked as `untrusted_text`. An agent reads them at its model's capped clearance, so a thread's text reaches a
  model only when the model is cleared for the thread. The thread's own `subject` is a property, shown unmarked as its
  title.
- **A near match** (the sender only shares a client's domain) is a possible match in Decisions, `kind: domain`, and
  becomes a link only when a person confirms it with `decide_match`.
- **From the mail server Sepia runs**, each message says the mailbox it was read from, and its thread takes the
  mailbox's level as a floor in `sepia.level_floors`. A personal mailbox's threads, and a shared one's that names the
  roles that read it, are held: every generic read sees them one past the top level, so no list, count, search, flag
  or agent finds them, and their attachments are held from search too. `mailboxes` and `thread` open a held thread
  for someone who may open every mailbox that holds it (`managed::mail::may_open`) and is cleared for the thread as it
  stands without the hold (`sepia_schema::open_level`). A mailbox Sepia doesn't know holds its thread for nobody.
  `visible` lets those same readers act on a held thread, such as answering their own mail.
- **What a message holds**: its HTML is cleaned to an allowlist (`src/mailsafe.rs`): no script, handler, style
  that loads anything, form, frame or SVG is left, a link opens outside, a tracking image (tiny, hidden or from a
  tracker) is always gone, and every other remote image waits in `data-blocked-src` until a person shows it, once or
  always for that sender. The screen shows it in a frame with `sandbox=""` and a policy that loads nothing. Incoming
  mail that reads as instructions to whoever handles it, or comes from a domain a letter or two from one the firm
  writes to or keeps on its records (never just one that wrote in), is marked in `warnings`, its thread `warned`,
  and flagged when the type has `warned`.
- **What a model may do with it**: on a warned thread a model (an agent, Ask or an AI over MCP) can't run an action
  that sends, nor give an address to any action (`untrusted_instruction`), and on any thread it can't send to an
  address that isn't on it (`address_not_on_thread`). The run's evidence names the threads it read (`threads_read`),
  which count too.
- **Sending**: an action on a thread that calls the mail system and has an undo window, run by a person themself on
  Sepia's screens, counts as their approval and goes after its window, so a person's own reply from their personal
  mailbox needs nobody else. A model's draft waits for a person's approval, then its window, in which `stop_run` stops
  it. Every other approved run still goes ahead at once.
- **Calendars and address books**: a JMAP server's or Microsoft 365's events become the pack's `Schedulable` type (Email's
  `Meeting`), linked by attendee address and held as their mailbox is. One that's called off says so in `called_off`.
  A card from a shared JMAP address book nobody
  has a record of becomes a contact. A held address book's cards aren't filed: a contact held from everyone else
  would be in nobody's list and would hold every thread linked to it.

## Setups

`src/setups.rs` is Settings' setups: each chat (Slack, Teams, Discord, Email), model provider
and sign-in provider is a tile with its state, and one sheet sets it up, as Build's Connect connects a source.
`GET /api/setups` reads every tile: on or not, what it's set to as label and value pairs, and where each key comes from
(`env` or `sealed`), never the key. `POST /api/setups` takes `do`: `check` one step (pasted keys, or Teams' `address`),
`turn_on` a setup with its choices, `turn_off` one, `add_model` or `remove_model`. Only a person who may manage reads or
changes one, never an agent or someone acting for another, and each read and change is on the record as
`setups.<do>`, naming the setup, the step and which fields were given, never what they held.

Each check asks the system itself and says what Sepia found: Slack's workspace, channels and people by email, Discord's
bot, server and channels, Teams' tenant from the firm's Microsoft domain, the mail server from the address (known
providers, a Microsoft tenant, then the domain's published settings, then `smtp.` and `mail.`, checked with an SMTP
sign-in), a provider's models from its key, and a sign-in provider's issuer. An error says what went wrong in Sepia's
words and a fix, and never repeats what the system answered, which can quote what was sent. People found by email are
asked to confirm their link with a code (`channels::ask_to_link`), never linked by someone else.

What's pasted is sealed by `sepia_gateway::keys::seal` in `sepia.sealed_keys`, under the slot a variable of the same
name would fill (`SEPIA_KEY_SLACK_BOT_TOKEN`, `SEPIA_KEY_MODEL_<NAME>`, `SEPIA_KEY_SIGN_IN_SECRET` and the rest), and
bound to its use: the slot and the use are the seal's associated data and the row's, so a key sealed for Slack doesn't
open for a model that names the slot, a model's key opens only for that model at that host
(`sepia_gateway::model_use`), and the sign-in secret only for its issuer's host (`oidc::sign_in_use`). A variable that's
set wins (`keys::secret`, `keys::given`). An opened key is a `keys::Opened`, whose `Debug` says only that it's sealed.
A mailbox's login is sealed as a source's is (`logins::seal_login`), and the mail profile's DSN variable wins. The
`mailbox` setup does the same for the mailbox an app keeps as threads, such as Email's. For a server it doesn't know by
name, `check` first reads its JMAP session (`/.well-known/jmap`, then `/jmap/session`) as `address` (or `user`) with
`password`, at `server` or the server found from the address: one that offers JMAP mail and submission, and names only
its own host to call, such as Stalwart, gets a `jmaps://` login. Otherwise it signs in over SMTP and reads over IMAP at
`imap_server` or the provider's IMAP server. `kind` (`jmap` or `smtp`) skips trying the other. `turn_on` seals it for
the app's mail system, and `GET /api/setups` shows it as `mailbox` with where its login comes from. Turning a
setup off deletes its rows; removing a model deletes its key. Without `SEPIA_SECRETS_KEY` nothing typed is taken, and
the read says how to set it.

`src/socket.rs` keeps Slack's Socket Mode and Discord's gateway open from `sepia-engine http`, so neither needs Sepia at
a public address. Each is opened only to the chat's own hosts (`wss://` on `*.slack.com` or `*.discord.gg`, port 443,
over rustls with the web's roots; `ws://` on this machine only with `SEPIA_ALLOW_LOCAL_SERVICES=1`), reconnects with a
back-off, and opens again when the token or the live model changes. Slack's envelopes go to the same handlers as its
HTTP requests (`slack::from_socket`), each taken once and acknowledged with the answer; Discord's interactions go to
`discord::from_gateway` and are answered at Discord's callback, its id and token checked as plain first. Guard tests
are in `tests/setups.rs`, against local fakes of every system in the file.

## Channels

`src/channels.rs` is where people already talk, as one shape. Slack is its first carrier
(`src/slack.rs`, and [docs/slack.md](../../docs/slack.md) for setting it up), Discord its second (`src/discord.rs`, and
[docs/discord.md](../../docs/discord.md)), and Microsoft Teams its third (`src/teams.rs`, and
[docs/teams.md](../../docs/teams.md)). A carrier only says how a message looks there and how it gets there. What a message says, whom it's read as,
and what a button does are the same for every carrier:

- **Ceilings.** A workspace has a ceiling, a level and its compartments, like a model's endpoint, because what's posted
  leaves Sepia for another firm's servers. Slack isn't set up without one. A message to a person is read as them,
  capped at it (`Ceiling::cap`), and so is the copilot asked from Slack, whose session is capped there too. A shared
  channel has a ceiling of its own, which can't be above the workspace's, and is read as an account of its own,
  `slack:CHANNEL`, cleared for exactly that (`Ceiling::reader`). That account only reads: the engine refuses any write
  by it. So nothing above either ceiling is posted, even to someone cleared for it.
- **What's posted** is a `Post` (`src/channels/posts.rs`): lines, quotes, small print, a place for a note and buttons,
  with every value read through `Engine::call` as its reader. Work, a person's one queue (with batches of alike
  decisions first), a batch, a decision as its decision view (what changes before and after, what it sends, its reason
  with each cited number and where it was read, the signals open, what it bears on), a digest, and the copilot's answer.
  `slack/render.rs` turns a post into Block Kit and escapes all of it, so nothing from the data becomes a link or a
  mention.
- **Presses** come back as a `Press`, and run as the linked person, capped at the workspace's ceiling, through the same
  tools and approvals as the app (`channels::press`): take, mark waiting, approve or decline one decision or a batch,
  each decided on its own, and open a decision, a piece of work, a batch or the queue. Deciding counts only if the firm
  turned it on. In a shared channel the message is shown again as the channel reads it, never as whoever pressed, and
  what came of it goes to them alone.
- **Out through the outbox.** Every message is a row of `sepia.slack_messages` with a unique key, kept with the
  clearance it was read at, and, for a shared channel, the channel. Before it goes it's checked again: a person still
  linked and cleared for it at the workspace's ceiling as it is now, or a channel still set up whose ceiling still
  covers it. Lowering a ceiling stops what's already queued.
- **Pings** (`src/tools/pings.rs` and `src/pings.rs`). An agent asks a person about a piece of its own
  open work with `ask_person`. The person must read the work, and be cleared for all the session may read, its level
  and compartments, since the agent's words could say anything it read. The question keeps that clearance
  (`writer_level`, `writer_compartments`), so its words are withheld from anyone cleared for less, on the work's thread
  and on the person's own list if they're cleared for less later, and then it isn't sent to a channel. What it cites is read again as them and must
  give the same value, and no record the agent read that they can't is named in it by title or id, so it can't quote
  what they may not read; one that does isn't asked, with nothing saying why beyond that. It's marked
  `draft_saw_values` when it quotes source data. A person linked to a channel gets it there by direct message, capped
  at the ceiling, and otherwise, or if it's above the ceiling, it waits in All work, with nothing saying it was held
  back. The answer, from the message's box, a reply in its thread or `answer_question` in the app, is matched by the
  message's send-once key (`question-ID`) to the one asked, never by the sender's name. It goes on the work as a note by
  them at their clearance, and the agent is given the work again with the answer as untrusted words, never
  instructions. Mentions, watches that fire and work past its due time go where each person chose with
  `set_notifications`, only ever their own: their channel, email or only Sepia, at once or in the day's digest after
  its hour. Each is read as them there when it's sent, and again for the digest, and one they can't read isn't
  written down, so nothing counts it. Someone linked to more than one chat picks which with `set_notifications`'
  `chat` (in `sepia.chat_choices`, migration 32); until they do, or once that one is unlinked, it's the one linked
  last. Slack's or Discord's daily digest stands in for late-work pings. A carrier is the `Carrier` trait (`channels.rs`), so Discord and Teams add only
  that.
- **Discord** (`src/discord.rs`) is that and no more: `discord/render.rs` turns a post into embeds and buttons, escapes
  every character Discord's markdown reads (and `:`, so an address isn't made a link), and says the message mentions
  nobody; `discord/send.rs` posts through `sepia.discord_messages`, checked again as it goes, opening the person's
  direct channel first and sending a nonce Discord enforces. Interactions arrive at `/api/discord/interactions`, are
  checked against the application's Ed25519 public key over timestamp and body, must be under five minutes old, and are
  taken once by id (`sepia.discord_interactions`). Discord can't hold a box in a message, so a button on a post with a
  place for a note opens one (a modal) first, and the press runs when it's sent. A reply to a question is read by the
  bot from the person's direct messages each round, since Discord sends what people write only over its gateway; only
  a reply to that message, from the Discord user it was sent to, counts.
- **Teams** (`src/teams.rs`) is a carrier and nothing more. `teams/render.rs` turns a post into an
  Adaptive Card whose text is all `TextRun`s in `RichTextBlock`s, which Teams never reads as markdown, so nothing from
  the data becomes a link or a mention, and whose buttons are `Action.Submit` with the press's name and value.
  `teams/send.rs` posts through `sepia.teams_messages`, as Slack's table does, to the Bot Connector set in settings,
  with a token from Microsoft's client-credentials flow, opening a person's chat with Sepia when it hasn't one yet.
  `teams/verify.rs` checks each activity at `/api/teams/messages` as the Bot Framework's own before anything in it is
  read: an RS256 JWT signed by a key its OpenID metadata names and endorses for Teams, issued by
  `https://api.botframework.com`, for this app id, not expired (five minutes' skew), and naming the activity's own
  service URL. Then it must come from the firm's tenant. A person is linked by their Azure AD object id, and their
  chat is kept from what they send Sepia. An answer to a question is found by the id of the card it was pressed on, or
  the card a reply quotes, and only counts from the person it was sent to, in their chat with Sepia.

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

- **Who can run it.** `run` is what an actor needs for an action to exist for it at all. `eyes` says how many it
  needs from this actor: `0` runs at once, `2` needs one person, and `4` needs two.
- **Who can approve.** Only a person, with the clearance to run it, who can read the record now. Not whoever
  proposed it, whoever it says it's on behalf of, or the person the agent that proposed it works for.
- **Room.** An internal agent given room on an action (see [Trust that's earned](#trust-thats-earned)) needs no eyes
  for a run within its limit, still within its daily limit.
- **Limits.** `allowed_if` is enforced when an action is proposed, when it's approved and before it's sent, on the
  full data. The actor only learns whether it passed. A local action is tried out when it's proposed, so nobody is
  asked to approve what can't work.
- **Deleting** (language 0.2). An action's `delete: this` or `delete: params.x` takes one record out of every read,
  with its links and search entries, in the run's transaction. Its history keeps each value and link it held, and
  `_deleted`, with the run, so who deleted it and when is on the record. A finalized record, or a part frozen with one,
  is refused as `frozen`. Deleting a record Sepia keeps writes every part of it, so the action exists only for whoever
  may read all of it.
- **Writes a person hasn't reviewed**. An action calling an operation that a workspace's or an AI's pack brought,
  and the model didn't have, is refused as `not_reviewed` until a person who may manage apps reviews it
  (`Engine::reviewed_guard`), when it's proposed, approved and taken ahead.
- **Undo windows**. An action's `delay_seconds` (language 0.2, or a `0.1` pack's `undo_windows` in `app.yaml`)
  gives it a wait of 10 seconds to a day. A run of it that needs no eyes is tried out and `scheduled`
  instead, shown with `goes_at` and `seconds_left`, in the store as `pending` with `goes_at` set. Any person who may
  see the run, so may run the action, can `stop_run` it until then, from their own account; it's then `stopped`,
  with `stopped_by`, and nothing happens. When its time is up, Sepia takes it ahead as whoever proposed it
  (`waits::go_ahead_due`, every five seconds beside the server, and before each round of agents): its limits and
  eyes are worked out again, and it applies or goes to the outbox like an approved run. If it can't any more, it's
  stopped by `sepia`, saying why. A run that needs eyes still waits for them, and goes ahead once approved.
- **One at a time.** While a run is waiting, scheduled, pending or unknown, the same action on the same record is refused.
  That's what stops a double payment. `key` means a retry of the same attempt gets the same run back.
- **Rules.** An action that would break an invariant is refused, and nothing changes. It only counts rules that
  weren't already broken.
- **Levels.** A change that could raise a record works its level out in the same transaction, so it takes effect
  at once.
- **Writing down.** A record whose `raise` has fired isn't sent anywhere above what the system is cleared for, even
  if the field is released, and a value read from a raised record can't land somewhere less protected.
- **What people read.** A reason, a note and a raised flag can hold anything their writer could read, so they need
  the writer's clearance to read, and they're marked as untrusted, because they aren't instructions. So is any text
  given as a parameter. A record given as a parameter is withheld from anyone who can't read it. A person who holds
  less can still decide, from what they can read themselves.
- **What it changed.** A reply only names what the actor can read. An action can reach records it can't, and then
  it says `some_changes_withheld`.
- **Search after a change of level.** A merge, a confirmed match, an undone merge or an action that raises or lowers a
  record brings the search entries of that record, and of every record that links to it, in line in the same
  transaction (`sepia_search::index::refresh_since`), so a raised record's title isn't found through what links to it.
  An entry whose words change loses its vector until the next sync embeds it again, and nothing goes to a model then.
- **Merges.** A run and a flag follow their record if it's merged into another.
- **Flags.** There's one open flag per rule and record. A sync checks them all, an action checks its own record
  straight away, and the outbox worker checks them all after anything changes, and at least daily.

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
settles it with `done`, `done_without_changes` or `not_done`. If this worker stops part way through a call, the attempt
is on record, so it treats it the same way.

## What the guard does

- **A record the actor can't read doesn't come back.** Its type needs the actor's clearance, and its
  stored `_level` has to be at or below the actor's. A hidden record gives the same `not_found` as one that
  doesn't exist, and so does a record of a type it can't read.
- **A value it can't read is `{"withheld": true}`, never null.** The compiler works out what each property,
  link and function needs, including what a function reads through other functions.
- **A function that follows a link into a hidden record is withheld,** whatever that record holds. It
  ignores `filter` conditions on purpose: if a sharper filter could bring the answer back, an actor could
  test what's in a hidden record by writing sharper filters. So a withheld answer can reveal that a hidden
  record is linked, but nothing about what's in it.
- **Joins and chains read only what it may read.** Inside a lambda, such as `records.filter(s, s.vessel.flag == 'PA')`,
  a `one` link is a join rather than a lookup per record. Every record the join reaches passes the guard, and so does
  every record it passes over when a source gave a link two records, so a hidden one never decides which is shown.
  `reachable(step, n)` steps only through records it may read, so a hidden record in the middle of a chain connects
  nothing, and a function whose chain leads into a hidden record is withheld, like any link into one.
- **It can't filter, sort or group by what it can't read.** These are refused. They also run with hidden
  records treated as absent, so they never touch one.
- **A metric only counts what the actor may read,** and says so in `counts_only_what_you_may_read`.
- **Flags and actions:** a flag shows only if the actor can read everything its rule reads, including
  through links. An action it can't run doesn't appear.
- **A semantic object names nothing the reader can't see, and counts nothing hidden.** A value, link, measure or
  action the model puts above them is counted in its part's `withheld`, not named, because that's a fact about the
  model. Nothing about hidden data is counted: a link counts only the records they can read, a change to a value they
  can't read leaves no trace in the history, and a hidden signal or event isn't there at all. So a subscription is
  never told about a change only hidden data saw. A person and an agent at the same clearance read exactly the same parts.
  A person's comment is read at the record's level, so anyone who may read the record reads it, marked as untrusted
  text, and a comment on a record someone can't read leaves them no trace. `allowed_if` runs on the full data, and the actor
  only learns whether it passed.
- **A past read is at today's clearance.** `read` with `as_of` hides what the reader can't read now, however it
  stood then, and a record above them now isn't there, as now. A time the record was above them is refused with the
  same words as a time before it existed (`not_then`). `apply_levels` writes each change of a record's level into
  `sepia.history` as `_level`, at the time of the sync or action that caused it, so a value that changed while the
  record was above the reader leaves no trace: not in a past read, not in today's history, and not in when a value
  last changed, which shows as when the reader could first see it. A link rebuilt from the history counts only
  records within the reader's clearance both now and then.
- **Text from outsiders** comes back as `{"untrusted_text": "..."}`, wherever it comes from: a property, a
  function that reads one, a metric's group, or history. A number or a yes or no worked out from it isn't marked,
  because it can't carry instructions.
- **Every call is logged** in `sepia.audit`: who, at what clearance, the arguments, the model version, what
  was withheld, and the records disclosed. Those are the records that came back, any named in a value, and any
  a value was read from through `one` links. A function that runs over a list to give one number doesn't list
  each record it read, but the arguments and model version say what it read. Refusals are logged too. Triggers
  stop updates, deletes and `TRUNCATE`, though a role that owns the table could still drop them. A look or change a
  settings, manager or channel page makes is a line too, and like a call's it says in `through` which channel it came
  through. A settings change is a line saying it was `asked`, before it's tried, and then one saying whether it was
  `ok` or `refused`. A call that can't be logged
  returns nothing. A governed view can give a million rows, so its line names the view and its columns and says how
  many rows it gave, with a SHA-256 of their ids in order, in `disclosed`. It lists the ids themselves only when there
  are 1,000 or fewer. The rule is that every call is on the record, not every id.
- **Accounts are checked on every call,** so disabling one or changing its clearance counts from the next call,
  even on a server that's already running.
- **It fails closed.** If the latest sync used a different model, nothing runs, because the stored levels
  may be out of date. Database errors aren't passed on, and only their code goes in the server's log, because
  their messages can quote a stored value. Quarantined raw rows aren't reachable through any tool.
- **It says when it cuts something off.** A list of over 100 items comes back as `{"first": [...], "more": true}`.
  Metrics return the top 100 groups with `groups_total`, history the newest 100 with `more_changes`, and searches
  the top 20 with `more`. If search can't use the embedding model, it carries on by words and says
  `searched_by_meaning: false`. If it can't use the reranker, it keeps its own order.
  What the reader can't see is left out before anything is counted, so `more` and `more_changes` never stand for a
  hidden row, and `history` no longer marks a change to a value they can't read (the audit log's withheld does).
- **A sync doesn't hold up reads.** It only creates what's missing, because re-creating what exists would lock
  the audit log until the sync finished.

## The copilot and agents

Sepia doesn't run an LLM itself. A firm sets up endpoints in AI setup, each with the highest level it may receive and
the compartments it may receive (none unless a manager names them, with `--compartments` or in Settings), and each job
gets one. Any OpenAI-compatible endpoint works, which covers hosted routers, hosted models and a firm's own server. A
key lives in an environment variable, and only that variable's name is stored. Only variables named `SEPIA_KEY_*` are
read as a key (`sepia_gateway::keys`), checked when the key is read, so an endpoint can't name `SEPIA_STORE`, a source's
login or any other setting, even one saved before the rule. When an endpoint fails, a session keeps only the reply's
status, never what the provider wrote back, which can repeat what it was sent; pasting the key again in Build's Agents shows
the whole reply, since a test sends nothing of the firm's.

```bash
sepia-engine ai add samples/adventureworks router --url https://openrouter.ai/api/v1 --model some/model --runs external --highest-level internal --key-env SEPIA_KEY_ROUTER
sepia-engine ai test samples/adventureworks router
sepia-engine ai assign samples/adventureworks copilot router
sepia-engine ai assign samples/adventureworks embeddings router    # sepia-engine ai unassign to go back to the local model
sepia-engine ai assign samples/adventureworks reranking ranker     # or local:NAME for one on this machine, or off
```

**The copilot.** A person asks, with `sepia-engine ask` or `POST /copilot`, and it works at that person's clearance,
capped at what its endpoint may receive: its level, and only the compartments both hold. A follow-up starts again if
anything the session read has been raised beyond what it ran at, a record or a property, comparing the model each read
was under with today's; a model version Sepia has no copy of counts as raised. It reads and suggests. It can't change anything, and it isn't that person's
eyes, because whatever it does goes through `Engine::call` marked as acting through its session. An action it suggests
has been checked, and the person decides. What's on the person's screen comes as `about`, apart from the question (a
record, records by id, a list's definition, a board or a piece of work), and `reason::ask_about` reads it again as the
session, at the capped clearance, before the question. The model gets only what that read gave back, in a message of its
own, and a list's definition only if it's built from the model's names alone. What the session can't read isn't sent
at all, and the answer says `on_screen_withheld`.

A person may pick the model for a question: `POST /api/copilot` takes `model`, one of those `GET /api/copilot/models`
gives. Those are the models that answer, without a fine-tuned one that learned from more than the person may read. The
session is capped at what the picked one may receive. A follow-up may go to another model only if that one may receive
everything the conversation read, and starts again otherwise.

**Search from anywhere.** `find`, with `text`, is a screen-only tool behind Ctrl+K. It asks each of its sources in turn
(records by exact values and words, the person's boards by the title they're shown, and the actions they may run) in one
guarded, audited call, and counts nothing it leaves out. A new kind is one more source in `src/tools/find.rs`.

**Agents in a record's notes**. A person's comment that mentions an agent, `@` and its id, puts the record on
the agent's list for that comment (`agent_work` with `comment_id` and `asked_by`), and a round starts within five
seconds. The session gets the record and the thread's latest 20 notes, the question marked, and works within what both
the agent and the person who asked may read, capped at its endpoint, so the person learns nothing through it they
couldn't read. Its answer is a comment of its own, written with `[[n]]` where each number goes and the facts each comes
from, kept at the session's clearance. Only a reader cleared for all of that, person or model, reads its words and
numbers; anyone else sees `text: {withheld: true}` and no facts, since a model's words can name what it read above
them with no number to withhold. The thread it's sent leaves out notes written while the
record was above the session, as the record's history does for a person. An agent that can't be asked (off, no model,
or unable to read the record within the person's clearance) is refused as a name nobody has, and nothing is saved. It
only proposes, through the action's approvals: a run it starts is `on_behalf_of` the person who asked, so they can't
approve it, and room the agent was given doesn't apply. If it couldn't answer, it says so in the notes, in fixed words.

**Internal agents.** An agent is an account with a task, a model and the flags it handles, on its own clearance.
`sepia-engine agents` runs them, or `sepia-engine http --agents` beside the app, every 30 seconds. It takes each flag
once, up to ten a round, and if it can't reach a decision, or its model keeps failing, the flag goes to a person.

```bash
sepia-engine actor add samples/adventureworks chaser --kind agent --level internal --compartments procurement
sepia-engine agent set samples/adventureworks chaser --task "You chase late deliveries." --handles OrderLine.delivery_late
sepia-engine ai assign samples/adventureworks agent:chaser router
```

**What an agent read.** An action an agent proposes carries `evidence.parts_read`, the ids of every part of a semantic
object it read in that session, beside the facts its reason cites (over MCP, only the parts of the action's record and
of Sepia's own records about it, such as its signal), and a cited number from `read` names the part it
came from in `source.part`. The person deciding sees the same list. `evidence.read_at` says when it last read each
record, and each step of a session keeps its time (migration 5), so a person can read the record `as_of` then and see
what the agent saw, at their own clearance.

**Every number comes from a tool.** A model writes `[[1]]` where a number goes, and says which result holds it. Sepia
reads the value from that result itself, so what the model typed never reaches anyone as a number. Each one comes back
with the tool and arguments it came from, the records it was read from, and for a metric or a list, the query that
lists the records behind it.

```json
{ "text": "Acme has 2 open orders.", "facts": [{ "id": 1, "value": 2, "shown": "2", "source": {
    "tool": "metric", "args": { "name": "Order.open_count", "group_by": "supplier" }, "path": "/groups/0/value",
    "objects": ["Supplier/S1"], "counts_only_what_you_may_read": true,
    "records_behind": { "tool": "query", "args": { "type": "Order", "filter": "(supplier) == record(\"Supplier/S1\")" } } } }] }
```

- A number written in digits or words is refused, and the model is told to fix it. If it can't, there's no answer
  rather than an unbacked one. That goes for an agent's `reason` and `message` too, so a person deciding sees evidence,
  and for any `text` parameter of an action it runs, such as a reminder's `note`, since that can leave the firm: what's
  sent holds the values Sepia read.
- What's cited has to be something Sepia read. A literal in `fields` reads nothing, so it can't be cited. Nor can a
  refusal, a run's reason, or anything else a model could have written. A value worked out in CEL says how, in
  `worked_out_as`. Nothing withheld or empty can be cited.
- A placeholder can't be dressed up: `[[1]]k` and `[[1]][[2]]` are refused.
- This checks where numbers come from, not whether the sentence around them is right. A model can still pick the wrong
  metric. Number words only go so far, and a parameter it proposes is what it's proposing, not a claim, so it isn't
  checked, but it's marked as untrusted, and a person decides.

**What goes to a model.** Everything a model sees comes through `Engine::call` at the capped clearance. Accounts and
limits are checked on every turn, and a session stops if what it may read drops, because its turns so far would go again.
A follow-up stays at what it ran at, and stops if anything it read has since been raised. What a person types goes as
they typed it, so an answer says `capped_at` whenever the model may receive less than they can read.

**On the record.** `sepia.model_calls` holds every call: who for, which endpoint, what limit, sizes, tokens, outcome and
a hash of what was sent. `sepia.session_steps` holds what was said. An audit line made through a session says so in `via`.

**The API.** `sepia-engine http` serves `POST /api/copilot`, `GET /api/copilot/ID` and `POST /tools/NAME` on this machine,
and `GET /api/copilot` lists a person's conversations, each question with its own answer. A
program gives a token as a bearer token. A person signs in from a browser with `POST /api/sign-in`, gets a cookie that
scripts can't read and other sites can't send, and `GET /api/me` says who they are and what they can read, through a
`catalog` tool that agents aren't offered, which also lists the actions they may run on each type, and what each type's dossier shows first (`shows_first`, naming
only measures they may read). That's for screens: `read` gives an agent the parts it asks for, whatever a type says. It also gives their
`role` and the `spaces` it shows on the app's rail, from `sepia.roles`. That's navigation only: the guard never looks
at a role, and if the store can't be read, `/api/me` answers 503 `store_unavailable` rather than guess at a rail. An `export_chart` tool
reads a pinned chart again for saving as a file, so the export is on the record. A chart built only from model
names the viewer may read runs for them at their own clearance, under a title made from its read if they aren't
cleared for its writer. Any other chart, one with a typed filter, expression or value, a graph or a record, an argument
Sepia doesn't know, or a name the viewer can't read, isn't run for someone cleared for less than its writer: a board
shows it as withheld, and `export_chart` refuses it. Pinning keeps only a chart's tool and its arguments. A `titles` tool, also only for screens, names records the person can read, so a link reads by its title. Explore's
screens have their own: `spread` says how a set's values spread, property by property, counting only what the person
may read and a value in a record they can't read as withheld; `lately` gives the records they opened in the last 30 days
(from what their own screens asked as they opened), the sets they carried in and the analyses they opened, each read again now, or with `records_only`, as Home asks, the
records alone; `seen` keeps a set's question
for that. The ones for numbers are `analysis` and `measures` (`src/tools/analysis.rs`). `analysis` works out one of the model's
measures the way `metric` does, over a `period` and an `against` period, broken down `by` a path, pivoted `across` a
second one (the measure for each pair, with each row's and column's total, in the period), and `over_time` by month or
week, and places each record in time by `dated_by`, one of the type's dates: by default the last one the measure's
expression names, as `paid_on` in days to get paid. A period can be named, as `this_quarter` with `against` as
`same_days`, and `over_time` given as only its step, each worked out from today in UTC the way the app's calendar does,
so an analysis on a board stays the same analysis from day to day. Each number comes with how many records it covers and the condition
that picks them out, written with the group's value as a literal, so the screen opens them as a set. Only records the
reader may read are counted, a group whose value lies in a record they can't read is withheld and can't be opened, a
measure they can't read comes back withheld with what it needs, and an analysis whose condition, breakdown or date, or a
record its condition names, is above them is withheld whole. `measures` lists the model's measures by type, the
unreadable ones withheld with what they need, and never names a type the reader can't read. Saved work is
`lists`, `list`, `keep`, `share`, `pin`, `forget` and `export` (`src/tools/saved.rs`): a list is kept as its question
and read at each holder's clearance, a list whose question asks about what the holder can't read is withheld from them
whole, its title shows only to a holder cleared for its writer, as a board's does (anyone else sees who it's from), and
an export says whose view it is. `share` takes a `board` too, kept in `sepia.shares` with kind `board` and whether they may change it, and `export` a
`widget`. A board's decisions widget can read `decisions`, the Decisions queue, run as whoever looks at it with only
`kind` and `limit` kept. A board's widget can be an `analysis`, as a number, a table (a pivot when it has `across`), bars or a line;
read by someone cleared for less than its writer, it runs at their clearance unless `analysis_shown_to` finds that its
question asks about what they can't read, or carries anything beyond an analysis's own arguments, when it's withheld. `query`'s `via` can
start from `ids` or `text`, and follow up to six links. A run says who proposed it, whether a
person or an agent, what its record is called, and whether it's the person's to decide, wherever it's shown. A change from a browser also needs an `X-Sepia: 1` header, which another site
can't add, and so does signing in, as JSON, so another site's page can't sign a browser in as an account it chose. Ten
wrong passwords for one name from one address in 15 minutes and that address waits, not the name, so nobody can keep a
person out by guessing their password elsewhere. Past fifty for a name from every address together, each address gets
three, so guessing from many is slowed further and the person still signs in from their own (migration 27). A sign-in
lasts 12 hours, and disabling an account ends it at once. Each sign-in, refused sign-in and sign-out is in the audit log
as `sign_in` or `sign_out`, with the address it came from and never the password, and so are a bearer token that isn't
an account's (`http`) and an embed's wrong secret (`embed`), without the token or secret. If the store fails while a
sign-in is checked, the answer is 503 `store_unavailable`, with why only in the server's log. No account may be called
`sepia`, the name Sepia's own steps go by. A password is set with `sepia-engine person password`, from stdin, and only
its argon2 hash is kept. Signing in through the firm's identity provider (`src/oidc.rs`) is set up in Settings, and only
lets in a person a manager has linked there to who they are at the provider, by their external ID, under People and
accounts. A sign-in name here is never matched, and an email only once the provider says `email_verified` is `true`.
Starting a sign-in gives the browser a cookie for 10 minutes, `sepia_oidc`, holding a hash of its state and nonce, and
only a browser with it can finish that sign-in, so nobody can send someone else the link to finish a sign-in of their
own.
A new install's first admin is made in the browser (`src/first_run.rs`, migration 16). While nobody may manage Sepia,
`sepia-engine http` prints a one-time code to its log as it starts, and a new one when the last ends: 16 letters, which
work once, for an hour. Only the code's SHA-256 is kept, in `sepia.first_admin_codes`. `GET /api/first-run` tells the
sign-in screen whether the first admin can still be made, and `POST /api/first-run` with the code, a name and a
password makes a person cleared for everything in the model, and signs them in. Once anyone may manage Sepia, that's
refused whatever code is given, checked before the code is. Every wrong or ended code gets the same "That code isn't
right.", and after five wrong ones tries wait 15 minutes, the right code too, until a restart makes a new code. Each
try is in the audit log as `first_admin`, with the name it gave and never the code or the password. Guard tests are in
`tests/first_run.rs`.
The first-run setup (`src/setup.rs`) begins when that first admin is made on a workspace with no types and no
installed apps, and is kept in the `setup` setting; `GET /api/first-run` says `setup: true` when making the first admin
would begin one. Only that admin, while they may manage, is told of it, in `/api/me`'s `setup` (whether the frame shows,
or Home's card after a skip, and the steps left), and only they may use `GET /api/setup` and `POST /api/setup`: anyone
else gets `no_setup`, as if there were none. The steps keep the workspace's language (everyone's until they choose their
own), the firm's legal name and the workspace's name, give the model added in Agents' setups the modelling job, keep
what step 4 set up for Ready to list, and invite people: each is made an account at the level asked for (or as an admin)
with no password and their address for mail, and a link, `/invite/SECRET`, lets them choose a password once within 7
days and signs them in (`GET` and `POST /api/invite/SECRET`, rate-limited like the public pages). Only the link's hash is
kept (`sepia.invites`, migration 47), and it's in no response but the one that made it. Every step is on the audit log as
`setup.<what>`, without addresses, and every use of a link as `invite.open` or `invite.accept`. Once every step is done,
setup is complete and gone for good. Tests in `tests/setup.rs`.
`/api/agents` lists and makes agents, `/api/agents/ID` reads or changes one, and `/api/agents/ID/sessions/N` gives each
call it made. A person sees an agent only if they're cleared for all of it, can't make one cleared for more than they
are, and only the person it works for can change it. Each flag it handles must be one it can read.
`/api/manager/` is the manager: `ontology` and `pipeline` are its two views, `quarantine/TYPE` gives one type's failed
rows raw, `sync` runs a sync, and `onboardings` starts and steps through onboarding. Posting `{"fix": {"run": N}}` or
`{"fix": {"type": "Order"}}` to `onboardings` starts a draft from the live model to fix a sync that stopped or a type's rows
in quarantine, and `{"grow": "...", "sources": [...]}` starts one for a new goal, with any sources it brings in, or adds
both to the change already open for what people ask (`joined: true`), which reads and drafts them in turn; its step
`leave_out` takes out what isn't drafted yet, and `again` reads and drafts it again. A person who may read none of the
open change starts one of their own.
`sources/check` checks a source (see Sources). Each gets
a name like `fix_3`, and its profile starts at once, because its sources are known. A sync the manager starts is kept as
its run, and one from the command line keeps itself. It starts `sepia-worker` from beside
this program, or `--worker`, with `--python` for the connectors, and a source's login comes from this server's environment.
Only someone cleared for the top level and every compartment uses it, and each call is in the audit log as `manager.*`.
The server answers from the model in its folder, and when a sync loads a new version of that folder, each worker moves to
it before its next request. Until then it keeps the one the store was loaded with. Any other `GET` is the app's own
files, from `--app`. It's plain HTTP, so anywhere else needs something in front of it that
adds TLS, and `--secure-cookies`, which makes its cookies `Secure` and tells browsers to keep to HTTPS (HSTS, for a
year). Without it, as on this machine, cookies are sent over plain HTTP. If that proxy adds `X-Forwarded-For`, give
`--forwarded-for` too, so a wrong password counts against the address it came from rather than the proxy's. Never
give it without such a proxy, or anyone could claim any address. Every answer says `X-Content-Type-Options: nosniff`. At most half its workers answer questions at once, so questions can't stop anyone
approving anything.

**In production** (`SEPIA_PROD=1`, as `deploy/prod` runs it), `http` won't start without a random 64-hex
`SEPIA_SECRETS_KEY` (a file named by `SEPIA_SECRETS_KEY_FILE`, which the trial install uses, doesn't count), with
`SEPIA_ALLOW_LOCAL_SERVICES=1`, or with `--forwarded-for` but no `https://` `SEPIA_PUBLIC_URL`, and says how to fix each (`src/production.rs`). `GET /api/health` needs no account and answers only `ready`, `store` and
`worker`, 200 or 503. A SIGTERM stops it taking requests, lets the ones being answered finish, and ends it; `sepia-worker
outbox` likewise finishes the call it's sending.

**What one session can do** is bounded: 12 turns for the copilot and 15 for an agent unless set otherwise, 8 calls a turn, 5
changes, 600 KB of conversation and 10 minutes.

## Governed views

A firm's own BI tool reads Sepia over SQL, as a service account, at its clearance. Nothing is declared for it:

- **Each type the account may read is a view,** named after the type, with a row for each record it may read and a
  column for each property, `one` link and record function it may read. What it can't read isn't a column at all. A
  money value is two columns, `NAME` and `NAME_currency`, and a link gives the linked record's id, which is the `id` of
  that type's view. Every view has `id`, `title` and `withheld`.
- **A value withheld in one row,** because it follows a link into a record the account can't read, is null there, and
  that row's `withheld` names it, so a null never stands for withheld without saying so.
- **Each metric it may read is a view of one row,** named `Type_metric`, as `Order_open_count`, counting only what it
  may read. Grouping is done in the BI tool, over the types' views, since a metric grouped by a link over a million
  records still passes 30 s.
- Text isn't marked as untrusted here, because a BI tool isn't a model.

```bash
SEPIA_SERVICE_BI_SECRET=... sepia-engine actor add samples/adventureworks bi --kind service --level internal --secret-env SEPIA_SERVICE_BI_SECRET
sepia-engine sql samples/adventureworks --port 5433
```

An account is made in Build's External tools (`src/external.rs`), whose password is shown once, or from the command
line, where the secret is set where Sepia runs and never shown. Either way only its hash is kept, and it needs 32 characters or
more. A client connects to port 5433 with the account's id as the user, its secret as the password, and any
database name, such as `sepia`. Only a service account signs in, and only with its own secret. People and agents read
through the app and MCP, and a view can't be read over HTTP or MCP.

**How a read goes.** Behind each client connection is a sandbox database of that account's own, under a Postgres role
of its own, which has no rights in the store and whose password only the running server knows (`src/wire.rs`). The
sandbox holds the account's views, with only its columns, so the catalog queries a BI tool makes on connecting are
answered by real Postgres. Each view reads a table in the client's session, which is only there once Sepia has read the
view for the query that uses it. Before a query runs, Sepia works out which views it uses, from `EXPLAIN`, reads each
through `Engine::call` as the account (the `view` tool, which only this server can call), and loads the rows into the
session. Then the client's own SQL runs there, so joins, groupings and Power BI's folded queries work over only what
the guard gave, and the rows are dropped before the next query. A view used without being read first, such as through
SQL that builds its query as it runs, fails with a message saying so. Each read is in the audit log as the account,
`through` `sql`, and signing in is too, as `governed_views`. Of a client's start-up parameters only
`application_name`, `client_encoding`, `DateStyle`, `TimeZone`, `IntervalStyle` and `extra_float_digits` reach the
sandbox, so its role's five-minute `statement_timeout` holds at start-up, and a password message longer than 1 KB is
refused before it's read. A client can still change the timeout with `SET` in its own SQL.

**Where it listens.** `sepia-engine http` starts it beside the web server (`--no-sql` doesn't). With a certificate and
key it answers a client's request for TLS, ends TLS with rustls and passes the bytes on to the same session over a
loopback socket of its own, and takes a connection without TLS only from this machine (`wire::Plain`); without them it
won't listen beyond this machine. The password still goes as cleartext inside TLS: SCRAM sign-in isn't built. Each
query reads its views again whole, every column, so an
import is the fit. A query takes 0.4 s over 10,000 records and 1 s over 100,000, and 11 s over a million lines, nearly
all of it the guarded read following each line's `order` one at a time. A record function is worked out for each row
the same way, so on maritime `Shipment` takes 11 s for 975 rows and the rest under 2.2 s. Both get faster when links
outside lambdas are joins. `examples/governed_benchmark.rs` measures it.

## The typed SDK

`src/sdk.rs` writes a client for the model in TypeScript or Python, from `sepia-engine sdk generate MODEL_DIR
--lang ts|py --out DIR`, or from `GET /api/sdk?lang=ts|py`, which is the `sdk` tool, a tool for screens that agents
aren't offered. Generated from a folder, it names the whole model. Generated over HTTP, it's only for a person, as
themselves, with Build on their rail (`not_a_model_manager` otherwise), and names only what they may read and run,
decided as the guard decides it: types by `read`, values, links and measures by what each needs, a link or value that
names a type they can't read left out, actions by `run_need`, and parameters by `param_need`, an action whose required
parameter they can't see left out whole. Asking for it is on the audit log like any call.

The client has, for each type, an interface (TS) or dataclass (Py) of its values, record functions and links, a named
enum for each enum property, a union of the values `find` can give, a map of its links to the types they lead to, a
union of its metrics (`count` first) and a parameters type for each action. Each type's client has `find(filter or
options)` (`query`, giving the type's properties unless asked for others), `get(id, parts)` (`read`), `measure(name,
options)` (`metric`), `linked(id, link, options)` (`linked`, typed by the link's type) and one method per action
(`run_action`, with `reason` and `key`; an action that creates a record takes no id). `call(tool, args)` calls any
tool. Every call is `POST /tools/NAME` with the actor's token as a bearer token, so it's checked, approved and audited
as `api`, exactly as over MCP. A value comes back as itself, `{ withheld: true }`, or empty, and free text as
`{ untrusted_text }`; a refusal is thrown as `SepiaError` with its `code`, `message` and `fix`. A client made for
someone cleared for more only names more: it can't read more than its token's actor may.

Names are the model's own, made safe: one that would hide something the client uses, or clash with another, gets a
trailing underscore, and an action named like one of the methods is `run_` it. The output depends only on the model, so
`crates/http/tests/snapshots/sdk` keeps crm's and maritime's.

## Tests

```bash
sh scripts/test.sh quick guard::                        # Hand-written rows, every read tool at every clearance
sh scripts/test.sh quick acting::                       # Hand-written rows, every way an action can go
sh scripts/test.sh quick home::                         # What changed since the last visit, at every clearance
sh scripts/test.sh quick own::                          # Sepia's own things, at every clearance
sh scripts/test.sh quick investigate::                  # The canvas, cases, pins, notes and case reports, at two clearances
sh scripts/test.sh quick paths::                        # Paths within N steps, their bound, and what's hidden staying hidden
sh scripts/test.sh quick governed::                     # Governed views over SQL, through the guard, at two clearances
sh scripts/test.sh quick reasoning::                    # The loop, the gateway and agents, against a fake model in the test
py -3 tests/agent/reasoning.py                          # The loop with a real model, on the real sample
cargo test -p sepia-engine --test all real:: -- --ignored  # The synced sample, checked against SQL written by hand
sh scripts/test.sh quick meaning::                      # Search by meaning, with the real model
cargo test -p sepia-engine --test all questions:: -- --ignored --nocapture  # The model's example questions
py -3 tests/agent/run.py claude                         # Outside agents, with an account that has credit
cargo run --release -p sepia-engine --example raise_benchmark
cargo run --release -p sepia-http --example governed_benchmark -- million
py -3 scripts/messy_nas.py OUT                          # Makes a small firm's messy file server, with what each file holds
py -3 scripts/read_nas.py OUT                           # Reads it as Sepia does, and scores what it got: about ten minutes
```

Every suite is a module of one test binary, `tests/all.rs`, so the crate's tests link once, and each runs as
`cargo test -p sepia-engine --test all acting::`. The suites that serve the engine over HTTP, MCP or SQL, or run the
`sepia-engine` program, such as `guard`, `reasoning`, `slack` and `governed`, are `crates/http`'s, in its own
`tests/all.rs`, and `scripts/test.sh quick` finds a suite in either. A new file in `tests/` is added to the list in `all.rs`, and a test
fails until it is. `real` and `questions` copy the dev store's `sepia`, which a sync of the sample fills, so they stay on
the store at 55440. Every other suite works on the test store, as [Tests](../../docs/operations.md#tests) says.

A merged record's old ID still finds it through `open`, `linked`, `history` and `compute`, and its history
includes what it replaced. A hidden record's old ID looks like nothing, the same as its new one.

## What's not built yet

- **More of backups:** the programs a backup runs (pg_dump, pg_restore, age, restic, rclone, ssh-keyscan) go
  through `backups::tools::Commands`, which no test runs yet: the tests use `tools::Fake`. An SFTP destination signs in
  with a password and the server's SHA256 host key, not a key of its own. A backup is made whole in `SEPIA_BACKUP_WORK` (a volume of
  its own in deploy/prod) before it's sent, so that disk must hold one. Retention is restic's `forget --prune` on each destination after each
  backup, with no screen to change it yet beyond the `set_backup_retention` tool and `POST /api/manager/backups/settings`.

- **Reviewing a pack's new operations on a screen:** a workspace's or an AI's pack's new writes to other systems are
  reviewed with `POST /api/manager/apps/review`, and the store lists them as `to_review`, but Build's Apps has no button
  for it yet.
- **A rollback past a pack's transforms** brings back the version's `transforms.yaml` only for versions whose review
  kept it, which older ones don't.
- **More of undo windows and agents in notes:** an agent in the notes answers only what it was asked there, and isn't given
  the record's attachments. A countdown on the screen counts from when it was read, so a clock that's off by a few
  seconds shows it.
- **Rate limits and agent limits:** a session is bounded, but nothing limits how many a person starts, or what an agent
  spends in a day.
- **ACP:** only OpenAI-compatible endpoints are built. An outside agent reaches Sepia over MCP.
- **More of the tools that grow:** an MCP client's discoveries last only its connection, a type drops out whole rather
  than tool by tool, Sepia's own types have no tools of their own (they're read with `read` and `search`), `search`
  doesn't discover a type, and free text, times and lists aren't filters on `find_<Type>`.
- **More of gaps:** gaps are grouped by kind, type and the name the reporter gave, not by meaning, so two names for one
  thing are two groups. A gap reaches Build's Model tab, not the data manager's Decisions or Home.
- **More of watching:** a threshold's signal is in Decisions and work, but not in Home's "what changed", `flags` or the
  `Signal` type, and it moves at the next sync rather than when an action changes a record. A record's watch for
  changes compares with the value it had when watched.
- **More of value:** what's at stake is read as it is now, so a group's sum falls as its records are paid; the value
  when a signal opened isn't kept. A held-out item's work goes to nobody, even where a second agent handles its rule.
  Still to come are maritime's screening coverage and time from a list change to
  a flag.
- **More of channels:** Discord. Teams is tested only against a fake of the Bot Framework, not the real
  service. A post that may have gone out isn't checked against Slack's or Teams' history yet. An agent asks one person at a time about a piece of work, and can't withdraw a question.
- **Fast grouping across links:** inside a lambda a `one` link is a join, so a metric that follows links for every
  record of a million takes about 1 s. Outside one, as in a metric's `group_by` or a list's field, a link is still
  looked up for each record, which is fine for a page of 50, but grouping a million records by `order.supplier` still
  passes the 30 s limit.
- **Actions with several external calls,** and **list parameters:** the first isn't in this version of the language,
  and the second is refused when it's given.
- **Search for what an action changed:** the index catches up at the next sync, except for changes of level, which it
  follows at once. A record an action made isn't found by `search` until then, though `query` and `open` find it.
- **Documents:** the old `.doc`, `.xls` and `.ppt` files are kept but not read, so nothing in them is found, and nor is
  handwriting on a scan. A record is looked for by its number, or by a name of two words or more, and `Müller` isn't found as `Mueller`.
  A path between two records doesn't go through a document. What a document says of a record isn't compared with it yet.
- **Roles in Postgres:** the engine connects as a role that can write. Each read runs in a read-only
  transaction, but a separate read-only role isn't built.
- **Check order:** the guard is the first and cheapest condition in each query, and Postgres runs conditions
  in cost order, so hidden rows are dropped before anything else looks at them. That's how the planner behaves
  rather than something it promises. Errors don't carry values, but an expression that fails only on a hidden
  row could still be told apart from one that doesn't. A `security_barrier` view would make this a promise.
- **An old ID in an expression:** `record("Customer/old-id")` in a filter finds nothing once that record has
  merged. The ID it became comes back from `open`.
- **More of governed views:** SCRAM sign-in; a client certificate check; lists as columns;
  views declared in the model, for a firm that wants to choose what BI gets; and reading only what a query asks for,
  rather than each view whole.
- **A named record in a model's function:** `record("Supplier/102").name` gives null if that record is hidden,
  not `withheld`, because otherwise anyone could test which ids exist.
