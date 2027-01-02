# What's new

## 0.2.0

**Update if you run 0.1.0.** This version fixes security problems in it, listed below. Your data stays as it is: see
[Upgrading it](docs/operations.md#upgrading-it).

### New

- **Documents you can ask about.** Contracts, email and files are searched passage by passage, by words and by meaning,
  and a second model puts the best passages first.
- **Scans are read,** on your own server.
- **Drop in any file, or a whole folder.** Word, PowerPoint, text and photos of a page are read as PDFs are, and what
  can't be read says why. A mark such as "Confidential" in a header, a footer or a watermark counts.
- **Connect your own AI by signing in.** Give Claude, ChatGPT or Cursor Sepia's address, sign in and press Allow. Or paste
  one line, and your AI sets Sepia up with you: it connects your systems and has the types drafted, and you publish them.
- **When a document disagrees with a record,** Sepia asks you which is right, with the page beside it.
- **Decisions are things to do.** "Ask supplier for date, 247 order lines" is one line. Open it, tick the ones you mean
  and act on them together.
- **All your AI models in one place,** with a model for each job. Fireworks, Together, Groq, Cerebras, OpenRouter,
  Hugging Face, Nebius and DeepInfra are new.
- **Shopify, Jira and Snowflake** as sources, and spreadsheets in Google Drive and OneDrive.
- **Apps can be updated,** and what you changed in them stays.
- **Erasing a person** also covers email, conversations and what others wrote about them.
- **A new look,** light and dark, with a layout for phones.
- **Tables that show what's in them.** Totals, groups and signals in the list itself, the columns you pick, and three
  densities.
- **A record on one screen.** What it leads to and what happened to it scroll in their own cards.
- **Plain words.** A person "can see" something, a field says "who can see it", and what you may not see is "hidden". Pages
  with nothing in them yet, and systems Sepia can't read, aren't shown.
- **Two kinds of page.** Everything is a list or one thing's page: decisions, agents, uploads and the
  ontology are laid out like your records. An arrow leads back from whatever you open.
- **Setup in five short steps.** Connect an AI, then type your website and Sepia reads what your firm does from it. Connect
  a system or drop your files in, see the types it suggests, and invite your team.
- **Answers show where they come from.** Press a number in an answer to see its records, or a quote to see its sentence in
  the document.
- **Charts lead to their records.** Press a bar or a number to see what is behind it, and point at a line to read each
  month.
- **A change shows before beside after.** Each value it touches has both on one line.
- **Connecting a system takes two presses.** Sign in and press Connect, see the types Sepia found in it, and add them.
- **An agent from one sentence.** Say what it should do, and change any line of what Sepia makes of it. A new agent asks
  before everything it does until you let it act alone.
- **Adding someone is a name and a role.** The role says what they may read, and you send them a link to choose their
  own password on. A forgotten password is a new link too.
- **Who handles what is one list.** Each signal has one line in Settings, where you pick a person, a team or an agent.
- **Settings you can find.** They're forms in three groups, yours first, with a search over all of them.
- **Decisions has a front of its own.** It shows what to approve, do and check, with the signals behind each and what's at
  stake, beside what's assigned to you and what was decided lately. One press on a signal opens those records.
- **Ontology opens on everything in it.** Every type, by the system it comes from, with its rules and actions, beside
  what's changing and the latest versions.
- **Explore's front shows where to look.** Each type names what's waiting in it, such as "247 delivery late", and one press
  opens those records. What you opened lately and your lists stand beside it, and types without records are folded away.
- **Connect without leaving.** When an app needs a mailbox or another system, its setup opens beside the app.
- **Your AI can build an app.** Over MCP it gets a guide and a working example, and tries what it wrote on your records
  before you publish it. It hears what's slow, comes back empty or reads a column that isn't there.
- **An app's filters list what's in it.** Tick a tier or a status instead of typing it. The list stays put while the
  answer comes.
- **Pages open faster,** worked-out values and overviews most of all, and every time shows in
  your own time zone.
- **Reading a system you connect is about three times as fast.**
- **Importing a file is about thirty times as fast,** with every row still checked and on the audit log by itself.
- **The first search doesn't wait.** What the words find shows at once, while the search models load.

### Changed

- The trial setup now sends what you approve and runs agents. What was approved in 0.1.0 more than 7 days before the
  update isn't sent.
- AI models moved from Settings to Build, Agents, Models.
- The firm's mailbox is connected in Build with every other system, no longer in Settings. A login given there
  before still works.
- A token for your AI reads and uses Sepia's tools, and nothing else. Whatever changes Sepia itself needs you signed in.
- A mailbox on a private network needs its server pinned in production, as databases there do:
  [how](docs/operations.md#which-addresses-sepia-may-reach).
- Publishing a change no longer hides types it didn't touch from the people who read them.
- Apps drafted side by side can all be published. A draft follows the model when another one goes live first.
- An app's file that says something Sepia wouldn't read, such as a sort in words, is refused with what to write instead.
- An AI's calls that overlap no longer fail with "session has ended".
- Reading a CSV file no longer sometimes leaves a process that never ends.
- Google Drive reads My Drive, or the folder you give it. What others only shared with the account isn't read any more.

### Security

- A token could change settings outside the tools it was made for, and outlived a new password.
- Requests that say two things about where they end are refused, and slow or very large ones can't keep others waiting.
- A record's words could reach a model or a reader not cleared for them, in reading documents and in drafting a change.
- An approval counts only for what the approver was shown.
- Connections to file stores and backup servers are checked more strictly.
