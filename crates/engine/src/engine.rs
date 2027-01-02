//! Runs one tool call: checks the store still matches the model, reads in one read-only snapshot, and
//! logs it. A call that can't be logged returns nothing. A call that changes something commits together with
//! the line saying who did it, so nothing changes without being logged.

use crate::actors::Actor;
use crate::sql::{Joins, Mode, Shared, Translator, V, first_sql, json_sql, reach_sql, touched_sql};
use postgres::types::{ToSql, Type};
use postgres::{Client, Row};
use sepia_gateway::{Exchange, Purpose};
use sepia_ontology::Compiled;
use sepia_ontology::check::{Checker, Mem, Need};
use sepia_ontology::infer::{Read, Scope, Ty};
use sepia_schema::{connect_store, ensure_system_tables, table};
use serde_json::{Map, Value, json};
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::error::Error;
use std::time::Instant;

/// Why a call gave no answer. The actor reads this, so it says what to do next, and never says whether
/// a hidden record exists.
#[derive(Debug)]
pub struct Refusal {
    pub code: String,
    pub message: String,
    pub fix: String,
}

impl Refusal {
    pub fn new(code: &str, message: impl Into<String>, fix: impl Into<String>) -> Self {
        Self { code: code.into(), message: message.into(), fix: fix.into() }
    }

    pub fn not_found() -> Self {
        Self::new("not_found", "There's no such record, or you can't read it.", "Use `search` or `query` to find records.")
    }
}

impl From<postgres::Error> for Refusal {
    fn from(error: postgres::Error) -> Self {
        let code = error.code().map(|c| c.code().to_string());
        if code.as_deref() == Some("57014") {
            return Refusal::new("too_slow", "This took too long, so it was stopped.", "Narrow the filter, or ask for fewer fields.");
        }
        if code.as_deref() == Some("23505") {
            return Refusal::new("already_running", "Someone else just started this on the same record.", "Use `open` to see where it stands.");
        }
        // The database's own message can quote a stored value, and stderr goes to whoever started this
        // server, so only the code goes there.
        match error.code() {
            Some(code) => eprintln!("sepia: a query failed with SQLSTATE {}", code.code()),
            None => eprintln!("sepia: the store failed: {error}"),
        }
        Refusal::new(
            "cant_run",
            "This couldn't run, usually because a value doesn't fit what the expression does with it.",
            "Check the expression. Dates are written date(\"2026-07-01\"), and a string only converts to a date if it holds one.",
        )
    }
}

pub struct Checked {
    pub ty: Ty,
    pub reads: Vec<Read>,
}

/// One value to fetch for a record, which may turn out to be withheld.
pub struct Column {
    pub name: String,
    /// `None` when the actor's clearance doesn't cover it, so it never reaches the database.
    pub value: Option<String>,
    /// True when it follows a link into a hidden record.
    pub reach: Option<String>,
    /// The records its value is read straight from, for the audit log.
    pub touched: Option<String>,
    pub untrusted: bool,
    /// Its value is a list, so only the first part of a long one comes back.
    pub list: bool,
    /// Its value names records, for the audit log.
    pub names_records: bool,
}

/// What's being worked out during one call.
pub struct Call<'c> {
    pub actor: &'c Actor,
    /// Types with records above the actor's level. Only links into these can hide anything.
    pub hidden: BTreeSet<String>,
    pub records: Vec<String>,
    pub withheld: Vec<String>,
    /// What this call sent to a model, to go on the record once the snapshot is over.
    pub model_calls: Vec<(Purpose, Exchange)>,
    /// The question a search last made a vector of, and the vector, if there's one.
    pub asked: Option<(String, Option<String>)>,
    /// Whether this looks by words alone, since a model on this machine is still being loaded.
    pub by_words: bool,
    /// Where a governed view's rows go, as lines of Postgres's COPY text. Only the SQL server gives one.
    pub copy: Option<&'c mut (dyn FnMut(&[u8]) -> std::io::Result<()> + 'c)>,
    /// What a read of a governed view gave, for its audit line: how many rows, and a hash of their ids.
    pub disclosed: Option<Value>,
}

impl<'c> Call<'c> {
    pub fn new(actor: &'c Actor) -> Self {
        Call { actor, hidden: BTreeSet::new(), records: Vec::new(), withheld: Vec::new(), model_calls: Vec::new(), asked: None, by_words: false, copy: None, disclosed: None }
    }
}

pub fn withheld() -> Value {
    json!({ "withheld": true })
}

/// The most items of a list that come back as one value.
pub const LONGEST_LIST: usize = 100;

/// How long one statement may run on the engine's connection to the store, so a runaway filter can't hold it. A read
/// that sets a shorter limit for itself puts this back afterwards.
pub const STATEMENT_TIMEOUT: &str = "30s";

/// The most statements an import's chunk keeps prepared. Most of a row's statements are the same for every row; one
/// with a value written into its SQL is prepared each time, and only the first ones of those are kept.
const MOST_PREPARED: usize = 256;

/// The most statements kept prepared between calls (`Engine::rows`), and the most seen once that are remembered.
const MOST_KEPT: usize = 256;
const MOST_ASKED: usize = 8192;

/// How a transaction is committed. Postgres answers `COMMIT` on a transaction that has failed by rolling it back, with
/// no error, so a statement only a sound one can run goes first, in the same round trip, and fails if it isn't.
const COMMIT: &str = "SELECT 1; COMMIT";

pub fn untrusted(value: Value) -> Value {
    if value.is_null() { value } else { json!({ "untrusted_text": value }) }
}

/// A call's arguments as the audit log keeps them: a file's bytes, which can be 25 MB of someone's document, are only
/// counted there, never kept, wherever in the arguments they are, and a link's one-time code is never kept at all.
pub(crate) fn on_record(args: &Value) -> std::borrow::Cow<'_, Value> {
    fn holds_bytes(v: &Value) -> bool {
        match v {
            Value::Object(map) => map.iter().any(|(k, v)| (k == "content_base64" && v.is_string()) || k == "one_time_code" || holds_bytes(v)),
            Value::Array(items) => items.iter().any(holds_bytes),
            _ => false,
        }
    }
    fn counted(v: &Value) -> Value {
        match v {
            Value::Object(map) => Value::Object(
                map.iter()
                    .map(|(k, v)| match (k.as_str(), v.as_str()) {
                        ("content_base64", Some(text)) => (k.clone(), json!(format!("({} characters of a file, not kept here)", text.len()))),
                        ("one_time_code", _) => (k.clone(), json!("(a code, not kept here)")),
                        _ => (k.clone(), counted(v)),
                    })
                    .collect(),
            ),
            Value::Array(items) => Value::Array(items.iter().map(counted).collect()),
            other => other.clone(),
        }
    }
    if holds_bytes(args) { std::borrow::Cow::Owned(counted(args)) } else { std::borrow::Cow::Borrowed(args) }
}

/// Whether a type can carry words. A number or a yes or no can't carry instructions.
fn carries_words(ty: &Ty) -> bool {
    match ty {
        Ty::Str | Ty::Text | Ty::Any => true,
        Ty::List(inner) => carries_words(inner),
        _ => false,
    }
}

pub fn holds_text(ty: &Ty) -> bool {
    match ty {
        Ty::Text => true,
        Ty::List(inner) => holds_text(inner),
        _ => false,
    }
}

/// Who a line in the audit log is about.
pub(crate) struct Audited<'x> {
    pub id: &'x str,
    pub level: i32,
    pub compartments: Vec<String>,
    pub via: Option<&'x str>,
}

/// What the audit log's `through` says of a tool called over MCP (`sepia_http::mcp`).
pub const MCP: &str = "mcp";

/// Request-scoped ambient context carried by `Engine::with_context` / `Engine::with_through` and always restored on
/// return or unwind so one request can never leak `through`, `evidence_seen`, or `client_name` into the next.
#[derive(Debug, Clone, Default)]
pub struct CallContext {
    /// The channel the calls being made now came through, such as `slack`, when it isn't Sepia's own screens or API.
    pub through: Option<String>,
    /// What Sepia saw the caller read before this call, such as the parts an MCP client read on its connection. An
    /// action it runs keeps this as its evidence.
    pub evidence_seen: Option<Value>,
    /// The name a person gave the AI token calls are coming from, such as "Claude Code on the PC", set while an MCP
    /// connection with one is served, so a change it drafts and a link it asks for say which AI.
    pub client_name: Option<String>,
}

pub struct Engine<'a> {
    pub compiled: &'a Compiled,
    pub checker: Checker<'a>,
    pub client: Client,
    pub next: Cell<usize>,
    /// The channel the calls being made now came through, such as `slack`, when it isn't Sepia's own screens or API.
    through: Option<String>,
    /// What Sepia saw the caller read before this call, such as the parts an MCP client read on its connection. An
    /// action it runs keeps this as its evidence.
    pub(crate) evidence_seen: Option<Value>,
    /// The types Sepia owns, which no source fills.
    pub owned: BTreeSet<String>,
    /// How to start the worker, which opens a file a data lake lists (`open_file`). Without it, nothing can be opened.
    pub worker: Option<crate::manager::Worker>,
    /// The server's live updates, which its request threads give their notices to. Without one, a notice goes
    /// on the store's channel for whichever server is listening.
    pub events: Option<std::sync::Arc<crate::events::Hub>>,
    /// The name a person gave the AI token calls are coming from, such as "Claude Code on the PC", set while an MCP
    /// connection with one is served, so a change it drafts and a link it asks for say which AI.
    pub client_name: Option<String>,
    /// Whether an AI's own sign-in counts here (`ai_sign_in`), which only `/api/mcp` sets, for the request it answers.
    pub for_signed_in_ai: bool,
    /// Whether `client` is inside a transaction this engine began itself with `BEGIN`, so a line on the audit log is
    /// chained inside it, and commits with it, rather than in a transaction of its own (`crate::audit`).
    in_txn: bool,
    /// The chunk of an import's rows that holds the transaction (`begin_chunk`), so each call in it is a savepoint.
    pub(crate) chunk: Option<Box<Rows>>,
    /// The file an import is making runs from, while it makes them, so each run names it (`sepia.runs.imported`).
    pub(crate) importing: Option<String>,
    /// Where each input of the run a person is accepting from a dropped file was read, set by the engine itself and never
    /// by what a call gives (see `tools/pdfs.rs`). What a model read counts as accepted by that person.
    pub(crate) accepted: Option<Vec<crate::quotes::Quote>>,
    /// Statements prepared while an import's chunk is open, by their SQL (`rows`), dropped when it ends.
    prepared: HashMap<String, postgres::Statement>,
    /// Statements prepared for as long as the connection lives, by their SQL, and a hash of each asked once so far.
    kept: HashMap<String, postgres::Statement>,
    asked: std::collections::HashSet<u64>,
}

/// What the rows of an import's chunk have in common (`Engine::begin_chunk`): what's asked once for them all, and what
/// they leave for its end.
#[derive(Default)]
pub(crate) struct Rows {
    /// The types with records above whoever imports. Set once the first row found the model to be the store's own.
    hidden: Option<BTreeSet<String>>,
    /// The rows' keys that no run has yet.
    pub(crate) unused: HashSet<String>,
    /// The apps in the model.
    pub(crate) apps: Option<Vec<Value>>,
    /// Whether the next row's savepoint is there already.
    marked: bool,
    pub(crate) later: std::cell::RefCell<sepia_actions::Later>,
    /// The rows' lines for the audit log, as they'll be written.
    lines: Vec<String>,
    /// Set where the rows' runs are written together as the chunk ends, rather than each as it's made.
    pub(crate) together: Option<Together>,
}

/// The runs of a chunk whose rows only make records (`Acting::only_makes`). Each row is checked and answered as ever,
/// and nothing is written until the chunk ends, so there's nothing of a refused row to undo.
#[derive(Default)]
pub(crate) struct Together {
    /// Numbers taken for the runs, the next one last.
    pub(crate) numbers: Vec<i64>,
    pub(crate) runs: Vec<Kept>,
    /// The records the rows name that whoever imports may read.
    pub(crate) readable: HashSet<String>,
    /// Whether a row came that has to go alone, such as one that needs an approval.
    pub(crate) apart: bool,
    /// Whoever imports: their id, their level and their compartments.
    by: (String, i32, Vec<String>),
}

/// A run to be written as its chunk ends.
pub(crate) struct Kept {
    pub(crate) run: i64,
    pub(crate) key: String,
    pub(crate) params: Value,
    pub(crate) reason: String,
    pub(crate) evidence: Option<Value>,
}

impl<'a> Engine<'a> {
    /// Opens the store for a command that runs once, bringing it up to the latest migration first.
    pub fn open(compiled: &'a Compiled, store: &str) -> Result<Self, Box<dyn Error>> {
        let mut client = connect_store(store)?;
        ensure_system_tables(&mut client)?;
        Self::with(compiled, client)
    }

    /// Opens the store without looking at its migrations, for a thread that runs as long as the server does. The
    /// server brings the store up to date once, as it starts. Looking again on every open would stop these threads
    /// for good when a newer worker migrates the store under them, and a migration only adds, so this version keeps
    /// working on a newer store until it's restarted.
    pub fn connect(compiled: &'a Compiled, store: &str) -> Result<Self, Box<dyn Error>> {
        Self::with(compiled, connect_store(store)?)
    }

    /// Configures a newly opened Postgres connection once for Sepia (UTC timezone, statement timeout, pgvector, custom plans).
    pub fn configure_client(client: &mut Client) -> Result<(), Box<dyn Error>> {
        client
            .batch_execute(&format!("SET TIME ZONE 'UTC'; SET statement_timeout = '{STATEMENT_TIMEOUT}'; SET standard_conforming_strings = on; SET hnsw.iterative_scan = strict_order; SET plan_cache_mode = force_custom_plan;"))
            .map_err(|e| match e.as_db_error() {
                // These are Sepia's own settings, so the message quotes nothing stored.
                Some(db) => format!(
                    "Can't set up the connection to the store: {} (SQLSTATE {}). Check the store is Postgres 17 with pgvector 0.8 or newer, as in deploy/docker-compose.yml.",
                    db.message(),
                    db.code().code()
                ),
                None => format!("The connection to the store broke while it was being set up: {e}. Check Postgres is running, then try again."),
            })?;
        Ok(())
    }

    /// An engine on a connection `configure_client` has set up, so one can be used again and again.
    pub fn from_pooled(compiled: &'a Compiled, client: Client) -> Result<Self, Box<dyn Error>> {
        // Sepia's own things are types in every model, so a model can't take their names.
        if let Some(name) = crate::tools::reserved_type_names().into_iter().find(|n| compiled.ontology.object_types.contains_key(*n)) {
            return Err(format!("The model has a type called {name}, a name Sepia keeps for its own {name} records. Rename that type in the model, then sync again.").into());
        }
        let checker = Checker::from_compiled(compiled);
        let owned = sepia_schema::owned_types(&compiled.ontology, compiled.bindings.as_ref());
        Ok(Self { compiled, checker, client, next: Cell::new(0), through: None, evidence_seen: None, owned, worker: None, events: None, client_name: None, for_signed_in_ai: false, in_txn: false, chunk: None, importing: None, accepted: None, prepared: HashMap::new(), kept: HashMap::new(), asked: std::collections::HashSet::new() })
    }

    /// Releases the underlying Postgres connection back to the pool.
    pub fn into_client(self) -> Client {
        self.client
    }

    fn with(compiled: &'a Compiled, mut client: Client) -> Result<Self, Box<dyn Error>> {
        Self::configure_client(&mut client)?;
        Self::from_pooled(compiled, client)
    }

    /// What an actor needs for an action to exist for it: what the model's `run` says, and, where the action writes a
    /// type Sepia owns, every part of it the action writes, and the type itself if it creates records of it. No source
    /// holds those records, so nothing could put back what was written over, and nobody writes or makes what they
    /// couldn't read.
    pub fn run_need(&self, ty: &str, action: &str) -> Need {
        let mut need = self.checker.run_need(ty, action);
        let Some(declared) = self.compiled.ontology.object_types.get(ty).and_then(|t| t.actions.get(action)) else { return need };
        if self.owned.is_empty() {
            return need;
        }
        let (members, created) = sepia_actions::Acting::new(self.compiled, &self.checker).writes(ty, declared);
        for (owner, member) in &members {
            if self.owned.contains(owner) {
                need.join(&self.checker.member_need(owner, member));
            }
        }
        for made in &created {
            if self.owned.contains(made) {
                need.join(&self.checker.read_need(made));
            }
        }
        need
    }

    /// Whose token this is. One an AI got by its person signing in opens MCP alone, so it's nobody's anywhere else.
    pub fn authenticate(&mut self, token: &str) -> Result<Actor, Box<dyn Error>> {
        if token.starts_with(crate::actors::SIGNED_IN_AI) && !self.for_signed_in_ai {
            return Err("That token only opens MCP.".into());
        }
        crate::actors::authenticate(&mut self.client, &self.compiled.ontology, token)
    }

    /// Signs a person in from `source`, the address the try came from. See `actors::sign_in`.
    pub fn sign_in(&mut self, name: &str, password: &str, source: &str) -> Result<String, Box<dyn Error>> {
        crate::actors::sign_in(&mut self.client, name, password, source)
    }

    pub fn signed_in(&mut self, login: &str) -> Result<Actor, Box<dyn Error>> {
        crate::actors::signed_in(&mut self.client, &self.compiled.ontology, login)
    }

    pub fn sign_out(&mut self, login: &str) -> Result<(), Box<dyn Error>> {
        crate::actors::sign_out(&mut self.client, login)
    }

    /// Runs a call as whoever holds this token now, so disabling an account or changing its clearance
    /// counts from the next call, even on a server that's already running.
    pub fn call_with_token(&mut self, token: &str, tool: &str, args: &Value) -> Value {
        match self.authenticate(token) {
            Ok(actor) => self.call(&actor, tool, args),
            Err(_) => {
                let started = Instant::now();
                let id = crate::actors::id_of(&mut self.client, token).unwrap_or_else(|| "unknown".to_string());
                let refusal = Refusal::new("not_authorised", "This account can't be used.", "Tell whoever runs Sepia.");
                // Nobody's clearance applies to a refused account, so its level is logged as -1.
                let actor = Audited { id: &id, level: -1, compartments: Vec::new(), via: None };
                self.finish(actor, tool, args, Err(refusal), Vec::new(), Vec::new(), None, started)
            }
        }
    }

    /// Runs `f` with a scoped `CallContext`, restoring the previous context on normal return or unwind.
    pub fn with_context<R>(&mut self, ctx: CallContext, f: impl FnOnce(&mut Self) -> R) -> R {
        struct Guard<'e, 'a> {
            engine: &'e mut Engine<'a>,
            prev: CallContext,
        }
        impl Drop for Guard<'_, '_> {
            fn drop(&mut self) {
                self.engine.through = self.prev.through.take();
                self.engine.evidence_seen = self.prev.evidence_seen.take();
                self.engine.client_name = self.prev.client_name.take();
            }
        }
        let prev = CallContext {
            through: std::mem::replace(&mut self.through, ctx.through),
            evidence_seen: std::mem::replace(&mut self.evidence_seen, ctx.evidence_seen),
            client_name: std::mem::replace(&mut self.client_name, ctx.client_name),
        };
        let guard = Guard { engine: self, prev };
        f(guard.engine)
    }

    /// Runs `f` with `through` set for the duration of the closure, restoring the previous value on return or unwind.
    pub fn with_through<R>(&mut self, through: Option<&str>, f: impl FnOnce(&mut Self) -> R) -> R {
        let ctx = CallContext {
            through: through.map(str::to_string),
            evidence_seen: self.evidence_seen.clone(),
            client_name: self.client_name.clone(),
        };
        self.with_context(ctx, f)
    }

    /// A call a person made through another channel, such as a button in Slack. It's the same call, under the same
    /// guard, and the audit log says where it came from.
    pub fn call_through(&mut self, actor: &Actor, through: &str, tool: &str, args: &Value) -> Value {
        self.with_through(Some(through), |engine| engine.call(actor, tool, args))
    }

    /// Whether this call came from an AI over MCP, which acts as the person whose token it has.
    pub(crate) fn through_mcp(&self) -> bool {
        self.through.as_deref() == Some(MCP)
    }

    /// Marks every call from here on as made through a channel, or stops marking them with `None`.
    pub fn set_through(&mut self, through: Option<&str>) {
        self.through = through.map(str::to_string);
    }

    /// Names what the caller read before the calls from here on, such as the parts an MCP client read on its connection,
    /// as an action's evidence, or stops with `None`.
    pub fn set_evidence_seen(&mut self, seen: Option<Value>) {
        self.evidence_seen = seen;
    }

    /// Puts a look or a change a helper made outside `call` on the record, such as a settings page's: who, at their
    /// clearance, and the channel it came through, as `finish` does. Nothing it read is a record anyone can open, so it
    /// names none. False if it couldn't be logged.
    pub fn log_helper(&mut self, actor: &Actor, tool: &str, args: &Value, outcome: &str) -> bool {
        let compartments: Vec<String> = actor.clearance.compartments.iter().cloned().collect();
        let (version, through) = (self.compiled.version.clone(), self.through.clone());
        let args = on_record(args);
        let entry = crate::audit::Entry { actor_id: &actor.id, level: actor.clearance.level as i32, compartments: &compartments, model_version: &version, tool, args: &args, outcome, through: through.as_deref(), ..Default::default() };
        self.audit(&entry).is_ok()
    }

    /// Chains a line onto the audit log: inside the transaction this engine began, if it's in one, and otherwise in one
    /// of its own.
    pub fn audit(&mut self, entry: &crate::audit::Entry<'_>) -> Result<i64, postgres::Error> {
        if let Some(chunk) = &mut self.chunk {
            // An import's chunk keeps its rows' lines, writes them together as it ends, and saves nothing without them.
            chunk.lines.push(crate::audit::line(entry));
            return Ok(0);
        }
        if self.in_txn { crate::audit::append(&mut self.client, entry) } else { crate::audit::write(&mut self.client, entry) }
    }

    /// Begins a transaction of this engine's own on `client`, which `end` ends. Inside an import's chunk (see
    /// [`Self::begin_chunk`]) it's a savepoint in the chunk's transaction instead, so each call is still undone alone.
    fn begin(&mut self, how: &str) -> Result<(), postgres::Error> {
        // Rows written together write nothing until the chunk ends.
        if self.chunk.as_ref().is_some_and(|chunk| chunk.together.is_some()) {
            return Ok(());
        }
        // The row before left the next one's savepoint.
        if self.chunk.as_mut().is_some_and(|chunk| std::mem::take(&mut chunk.marked)) {
            return Ok(());
        }
        self.client.batch_execute(if self.chunk.is_some() { "SAVEPOINT one_call" } else { how })?;
        self.in_txn = true;
        Ok(())
    }

    /// Ends the transaction `begin` began, with `COMMIT` or `ROLLBACK`. Inside an import's chunk, it keeps the call's
    /// savepoint or goes back to it, and the chunk's transaction stays open.
    fn end(&mut self, ending: &str) -> Result<(), postgres::Error> {
        if let Some(chunk) = &mut self.chunk {
            if chunk.together.is_some() {
                return Ok(());
            }
            self.client.batch_execute(if ending == "COMMIT" { "RELEASE SAVEPOINT one_call; SAVEPOINT one_call" } else { "ROLLBACK TO SAVEPOINT one_call" })?;
            chunk.marked = true;
            return Ok(());
        }
        self.in_txn = false;
        self.client.batch_execute(if ending == "COMMIT" { COMMIT } else { ending })
    }

    /// Opens one transaction for a chunk of an import's rows (`crate::import`). Each row is still its own call, with
    /// its own checks and its own line on the audit log, each a savepoint inside this transaction, so a refused row is
    /// undone alone. The chunk commits once, with every row's line, or not at all. A run made inside it names the file
    /// it was imported from. `keys` are the rows' own, which are looked for among the actor's runs here.
    pub(crate) fn begin_chunk(&mut self, actor: &Actor, file: &str, keys: Vec<String>) -> Result<(), postgres::Error> {
        // The rows of one file are alike, so here one plan does for them all.
        self.client.batch_execute("BEGIN; SET LOCAL plan_cache_mode = auto;")?;
        self.in_txn = true;
        self.importing = Some(file.to_string());
        let used = self.client.query_typed("SELECT run_key FROM sepia.runs WHERE actor_id = $1 AND run_key = ANY($2)", &[(&actor.id, Type::TEXT), (&keys, Type::TEXT_ARRAY)])?;
        let mut unused: HashSet<String> = keys.into_iter().collect();
        for row in used {
            unused.remove(row.get::<_, &str>(0));
        }
        self.chunk = Some(Box::new(Rows { unused, ..Default::default() }));
        Ok(())
    }

    /// Does what the chunk's rows left for its end, writes their lines on the audit log, and commits it, or fails.
    /// It gives `false`, with nothing kept, if a change to the model was published since the chunk began. Every row in it
    /// is a run of this one action.
    pub(crate) fn save_chunk(&mut self, ty: &str, action: &str) -> Result<bool, Refusal> {
        self.write_together(ty, action)?;
        if self.model_moved()? {
            return Ok(false);
        }
        let Some(chunk) = self.chunk.take() else { return Ok(false) };
        let chunk = *chunk;
        chunk.later.into_inner().finish(&mut self.client, self.compiled, &self.checker).map_err(|p| self.refusal_of(p))?;
        // Nobody else's line is written from here until it commits.
        if !chunk.lines.is_empty() {
            crate::audit::append_line(&mut self.client, &chunk.lines.join(";"))?;
        }
        self.client.batch_execute(COMMIT)?;
        self.close_chunk();
        Ok(true)
    }

    /// Has the chunk's runs written together as it ends, with a number for each of its rows and the records they name
    /// that the actor may read, `named` by type.
    pub(crate) fn go_together(&mut self, actor: &Actor, rows: usize, named: &BTreeMap<&str, BTreeSet<&str>>) -> Result<(), Refusal> {
        let numbers = self.rows("SELECT nextval('sepia.runs_id_seq') FROM generate_series(1, $1::bigint)", &[&(rows as i64)])?;
        let by = (actor.id.clone(), actor.clearance.level as i32, actor.clearance.compartments.iter().cloned().collect());
        let mut together = Together { numbers: numbers.iter().rev().map(|r| r.get(0)).collect(), by, ..Default::default() };
        for (ty, ids) in named {
            let ids: Vec<&str> = ids.iter().copied().collect();
            let readable = self.read_plainly(&Call::new(actor), ty, &ids)?;
            together.readable.extend(readable.keys().map(|id| format!("{ty}/{id}")));
        }
        if let Some(chunk) = &mut self.chunk {
            chunk.together = Some(together);
        }
        Ok(())
    }

    /// Writes the runs the chunk kept, and what they make. All of them are runs of this one action.
    fn write_together(&mut self, ty: &str, name: &str) -> Result<(), Refusal> {
        let (Some(chunk), Some(action)) = (&mut self.chunk, self.compiled.ontology.object_types.get(ty).and_then(|t| t.actions.get(name))) else { return Ok(()) };
        let Some(Together { runs, by: (actor, level, held), .. }) = chunk.together.as_mut().filter(|together| !together.runs.is_empty()) else { return Ok(()) };
        let (mut ids, mut keys, mut params, mut reasons, mut evidence) = (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());
        for kept in std::mem::take(runs) {
            ids.push(kept.run);
            keys.push(kept.key);
            params.push(kept.params);
            reasons.push(kept.reason);
            evidence.push(kept.evidence);
        }
        self.client.query_typed(
            "INSERT INTO sepia.runs (id, run_key, params, reason, evidence, object_type, action, model_version, actor_id, writer_level, writer_compartments, imported, approvals_needed, state, finished_at)
             SELECT r.*, $6, $7, $8, $9, $10, $11, $12, 0, 'done', now() FROM unnest($1, $2, $3, $4, $5) AS r",
            &[
                (&ids, Type::INT8_ARRAY),
                (&keys, Type::TEXT_ARRAY),
                (&params, Type::JSONB_ARRAY),
                (&reasons, Type::TEXT_ARRAY),
                (&evidence, Type::JSONB_ARRAY),
                (&ty, Type::TEXT),
                (&name, Type::TEXT),
                (&self.compiled.version, Type::TEXT),
                (actor, Type::TEXT),
                (level, Type::INT4),
                (held, Type::TEXT_ARRAY),
                (&self.importing, Type::TEXT),
            ],
        )?;
        let acting = sepia_actions::Acting::new(self.compiled, &self.checker).leaving(Some(&chunk.later));
        let written = acting.write_new(&mut self.client, ty, action);
        written.map_err(|p| self.refusal_of(p))
    }

    /// Rolls back a chunk that wasn't saved.
    pub(crate) fn undo_chunk(&mut self) {
        let _ = self.client.batch_execute("ROLLBACK");
        self.close_chunk();
    }

    fn close_chunk(&mut self) {
        self.chunk = None;
        self.prepared.clear();
        self.importing = None;
        self.in_txn = false;
    }

    /// The channel the calls being made now came through, if any. An embed's route sets `embed:N` once it has checked
    /// the embed's secret, and that's the only way a board is opened through an embed.
    pub fn through(&self) -> Option<&str> {
        self.through.as_deref()
    }

    pub fn call(&mut self, actor: &Actor, tool: &str, args: &Value) -> Value {
        self.call_with(actor, tool, args, None)
    }

    /// Puts something done outside `call` on the audit log, written as [`Self::finish`] writes a call's line: who, at
    /// what clearance, for whom, through what, and how it went.
    pub fn log_line(&mut self, actor: &Actor, tool: &str, args: &Value, outcome: &str) -> Result<(), postgres::Error> {
        let compartments: Vec<String> = actor.clearance.compartments.iter().cloned().collect();
        let (version, through) = (self.compiled.version.clone(), self.through.clone());
        let args = on_record(args);
        let entry = crate::audit::Entry {
            actor_id: &actor.id,
            level: actor.clearance.level as i32,
            compartments: &compartments,
            model_version: &version,
            tool,
            args: &args,
            outcome,
            via: actor.via.as_deref(),
            through: through.as_deref(),
            ..Default::default()
        };
        self.audit(&entry)?;
        Ok(())
    }

    /// What an answer that couldn't be put on the record is replaced with.
    pub fn not_recorded() -> Value {
        json!({
            "error": "audit_failed",
            "message": "This couldn't be put on the record, so it wasn't done and isn't shown.",
            "fix": "Try again in a minute. If it keeps failing, tell whoever runs Sepia.",
        })
    }

    /// Runs `change`, which writes its own line on the audit log, in one transaction, and keeps what it did only if its
    /// answer has no `error`. It gives [`Self::not_recorded`] when its line can't be written. Like `logged_change`'s, it
    /// must not make calls of its own.
    pub fn recorded(&mut self, change: impl FnOnce(&mut Self) -> Value) -> Value {
        if self.begin("BEGIN").is_err() {
            return Self::not_recorded();
        }
        let value = change(self);
        if value.get("error").is_some() {
            let _ = self.end("ROLLBACK");
            return value;
        }
        if self.end("COMMIT").is_err() { Self::not_recorded() } else { value }
    }

    /// Makes a change and puts it on the audit log together, or neither. `change` runs in a transaction and gives its
    /// answer, with `error` set if it refused. A refusal changes nothing and is on the record too. `change` must not
    /// make calls of its own, since each runs in its own transaction.
    pub(crate) fn logged_change(&mut self, actor: &Actor, tool: &str, args: &Value, change: impl FnOnce(&mut Self) -> Value) -> Value {
        let not_logged = json!({
            "error": "audit_failed",
            "message": "This change couldn't be put on the record, so it wasn't made.",
            "fix": "Try again in a minute. If it keeps failing, tell whoever runs Sepia.",
        });
        if self.begin("BEGIN").is_err() {
            return not_logged;
        }
        let value = change(self);
        if value.get("error").is_some() {
            let _ = self.end("ROLLBACK");
            return match self.log_line(actor, tool, args, "refused") {
                Ok(()) => value,
                Err(_) => not_logged,
            };
        }
        if self.log_line(actor, tool, args, "ok").is_ok() && self.end("COMMIT").is_ok() {
            self.announce(tool, args);
            return value;
        }
        let _ = self.end("ROLLBACK");
        not_logged
    }

    /// A read of a governed view, whose rows go to `copy` as lines of COPY text rather than back in the answer, because
    /// there can be a million of them. It's the same call, under the same guard, and on the record the same way.
    pub fn call_copy(&mut self, actor: &Actor, tool: &str, args: &Value, copy: &mut dyn FnMut(&[u8]) -> std::io::Result<()>) -> Value {
        self.call_with(actor, tool, args, Some(copy))
    }

    fn call_with<'c>(&mut self, actor: &'c Actor, tool: &str, args: &Value, copy: Option<&'c mut (dyn FnMut(&[u8]) -> std::io::Result<()> + 'c)>) -> Value {
        let started = Instant::now();
        // The names inside a statement count from one in every call, so the same question is the same text each time and
        // finds itself kept prepared (`kept_rows`).
        self.next.set(0);
        // A link or a request form opens one page, so it calls only the tools of that page, and nothing else calls
        // those. Either way the call is on the record, refused, as one for a tool that isn't there.
        if (actor.kind == crate::public::PUBLIC) != crate::public::TOOLS.contains(&tool) {
            let refusal = Refusal::new("unknown_tool", format!("There's no tool `{tool}` that you can use."), "Use the tools you were given.");
            let compartments = actor.clearance.compartments.iter().cloned().collect();
            let audited = Audited { id: &actor.id, level: actor.clearance.level as i32, compartments, via: actor.via.as_deref() };
            return self.finish(audited, tool, args, Err(refusal), Vec::new(), Vec::new(), None, started);
        }
        // A person's token over MCP or the HTTP bearer API is a client working for them, often a model or script, and
        // that isn't their eyes.
        if actor.kind == "person" && matches!(self.through.as_deref(), Some(MCP | "api")) && crate::toolset::EYES_ONLY.contains(&tool) {
            let over_mcp = self.through.as_deref() == Some(MCP);
            let refusal = Refusal::new(
                if over_mcp { "not_over_mcp" } else { "not_over_api" },
                if over_mcp {
                    "This is for a person's own eyes, as deciding, merging records and sending links outside are, and a client over MCP works for them, so it can't."
                } else {
                    "This is for a person's own eyes, as deciding, merging records and sending links outside are, and a call with a token works for them, so it can't."
                },
                "Do it in Sepia, or from a chat's buttons, as yourself.",
            );
            let compartments = actor.clearance.compartments.iter().cloned().collect();
            let audited = Audited { id: &actor.id, level: actor.clearance.level as i32, compartments, via: actor.via.as_deref() };
            return self.finish(audited, tool, args, Err(refusal), Vec::new(), Vec::new(), None, started);
        }
        // A batch is many decisions, each its own call with its own transaction and its own line in the audit log.
        if tool == "decide_batch" {
            return self.decide_batch(actor, args, started);
        }
        // An import is many runs of a type's create action, each its own call, and the reads that find what's there.
        // While it runs, the spreadsheet is held, so the person's frame shows it working.
        if tool == "import" {
            let held = self.hold(actor, args);
            let answer = self.import(actor, args, started);
            if let Some(held) = held {
                self.let_go(held, &answer);
            }
            return answer;
        }
        // A dropped file is kept, then read, then maybe asked about, each on the record, and held the same way.
        if tool == "drop_file" {
            let held = self.hold_pdf(actor, args);
            let answer = self.drop_file(actor, args, held, started);
            if let Some(held) = held {
                self.let_go(held, &answer);
            }
            return answer;
        }
        // A row an import runs says how far it has got.
        if tool == "run_action"
            && let Some(key) = args.get("key").and_then(Value::as_str)
            && key.starts_with("import:")
        {
            self.import_row(actor, key);
        }
        // Replaying an agent on an eval set is a model session per case, each its own calls, in a dry run.
        if tool == "run_agent_eval" {
            return self.run_agent_eval(actor, args, started);
        }
        // Build.s operations as tools: checked for who.s calling, and on the record with only what each names.
        if crate::build::is_tool(tool) {
            return self.build_tool(actor, tool, args);
        }
        // Saving a grid's rows is a run of each row's own action, each its own call.
        if tool == "save_parts" {
            return self.save_parts(actor, args, started);
        }
        // A type's own tool, such as find_Invoice, is the general tool it stands for, so it's checked and logged as that.
        let resolved = crate::toolset::resolve(self, actor, tool, args);
        let (tool, args) = match resolved {
            Some(Ok((general, asked))) => (general, asked),
            Some(Err(refusal)) => {
                let compartments = actor.clearance.compartments.iter().cloned().collect();
                let audited = Audited { id: &actor.id, level: actor.clearance.level as i32, compartments, via: actor.via.as_deref() };
                return self.finish(audited, tool, args, Err(refusal), Vec::new(), Vec::new(), None, started);
            }
            None => (tool.to_string(), args.clone()),
        };
        let (tool, args) = (tool.as_str(), &args);
        let mut call = Call::new(actor);
        call.copy = copy;
        let writes = crate::acting::writes(tool, args);
        // A model working for a person only reads. Whatever it suggests, that person decides. Saying what it couldn't
        // find in the model changes nothing of the firm's, so the copilot may report a gap, and opening a file only keeps
        // what it read, at the file's own level, so the copilot may open one it's cleared for.
        let result = if writes && actor.kind == "person" && actor.via.is_some() && tool != "report_gap" && tool != "open_file" {
            Err(Refusal::new("reads_only", "This only reads. Changing anything is for the person to decide.", "Suggest it instead."))
        } else if writes && actor.kind == crate::channels::CHANNEL {
            // A shared channel's account only reads what's posted there. Whoever presses a button acts as themselves.
            Err(Refusal::new("reads_only", "A channel only reads. Changing anything is for a person, as themselves.", "Press the button as yourself, linked to Sepia."))
        } else if writes && actor.kind == crate::dashboards::EMBED {
            // An embed's own account, for whoever isn't signed in, only reads the board it was made for.
            Err(Refusal::new("reads_only", "An embedded board only reads. Changing anything is for a person, signed in to Sepia.", "Open the board in Sepia to change it."))
        } else if writes {
            self.in_transaction(&mut call, tool, args)
        } else {
            self.in_snapshot(&mut call, tool, args)
        };
        let (records, withheld, model_calls, disclosed) = (call.records, call.withheld, call.model_calls, call.disclosed);
        let compartments = actor.clearance.compartments.iter().cloned().collect();
        let audited = Audited { id: &actor.id, level: actor.clearance.level as i32, compartments, via: actor.via.as_deref() };
        if !writes {
        let value = self.finish(audited, tool, args, result, records, withheld, disclosed, started);
            // What went to a model is on the record too, and a call that can't say so gives nothing back.
            for (purpose, exchange) in &model_calls {
                if sepia_gateway::log(&mut self.client, purpose, exchange).is_err() {
                    return json!({ "error": "audit_failed", "message": "This call couldn't be logged, so its answer isn't returned.", "fix": "Tell whoever runs Sepia." });
                }
            }
            return value;
        }
        // What's refused changes nothing, so it's only left to log. What went ahead commits with its log line.
        let went_ahead = result.is_ok();
        if !went_ahead {
            let _ = self.end("ROLLBACK");
        }
        let value = self.finish(audited, tool, args, result, records, withheld, disclosed, started);
        if !went_ahead {
            return value;
        }
        let failed = value.get("error").is_some();
        let ending = if failed { "ROLLBACK" } else { "COMMIT" };
        match self.end(ending) {
            Ok(()) => {
                // What committed is told to the screens open on it, as a notice with no data. An import's chunk
                // hasn't committed yet: the import tells them once it has.
                if !failed && self.chunk.is_none() {
                    self.announce(tool, args);
                }
                value
            }
            Err(error) => {
                let _ = self.end("ROLLBACK");
                let refusal = Refusal::from(error);
                json!({ "error": refusal.code, "message": "This couldn't be saved, so nothing changed.", "fix": refusal.fix })
            }
        }
    }

    /// Runs a call that changes something. It stays open for the caller to log and commit.
    fn in_transaction(&mut self, call: &mut Call<'_>, tool: &str, args: &Value) -> Result<Value, Refusal> {
        self.begin("BEGIN")?;
        self.checked_tool(call, tool, args)
    }

    /// Logs a call and returns its answer, or nothing if it can't be logged.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn finish(
        &mut self,
        actor: Audited<'_>,
        tool: &str,
        args: &Value,
        result: Result<Value, Refusal>,
        mut records: Vec<String>,
        mut withheld: Vec<String>,
        disclosed: Option<Value>,
        started: Instant,
    ) -> Value {
        let (outcome, value) = match result {
            Ok(value) => ("ok", value),
            Err(refusal) => ("refused", json!({ "error": refusal.code, "message": refusal.message, "fix": refusal.fix })),
        };
        records.sort();
        records.dedup();
        withheld.sort();
        withheld.dedup();
        let millis = started.elapsed().as_millis().min(i32::MAX as u128) as i32;
        let (version, through) = (self.compiled.version.clone(), self.through.clone());
        let on_the_record = on_record(args);
        let entry = crate::audit::Entry {
            actor_id: actor.id,
            level: actor.level,
            compartments: &actor.compartments,
            model_version: &version,
            tool,
            args: &on_the_record,
            outcome,
            records: &records,
            withheld: &withheld,
            millis,
            via: actor.via,
            through: through.as_deref(),
            disclosed: disclosed.as_ref(),
        };
        let logged = self.audit(&entry);
        match logged {
            Ok(_) => value,
            Err(_) => json!({
                "error": "audit_failed",
                "message": "This call couldn't be logged, so its answer isn't returned.",
                "fix": "Tell whoever runs Sepia.",
            }),
        }
    }

    fn in_snapshot(&mut self, call: &mut Call<'_>, tool: &str, args: &Value) -> Result<Value, Refusal> {
        // Inside an import's chunk, a read sees the chunk's rows so far, and whatever it might change is undone.
        let (opening, ending) = if self.chunk.is_some() { ("SAVEPOINT one_read", "ROLLBACK TO SAVEPOINT one_read; RELEASE SAVEPOINT one_read") } else { ("BEGIN READ ONLY ISOLATION LEVEL REPEATABLE READ", "ROLLBACK") };
        self.client.batch_execute(opening)?;
        let result = self.checked_tool(call, tool, args);
        // Reading changes nothing, so this ending can't lose anything. It only matters if it fails.
        let ended = self.client.batch_execute(ending);
        let value = result?;
        ended?;
        Ok(value)
    }

    /// Whether the store was loaded with another model than this one, as when a change is published while a request runs.
    /// An empty workspace's store was never loaded with any model, and it has no types, so it has no levels to be stale.
    pub(crate) fn model_moved(&mut self) -> Result<bool, Refusal> {
        let latest = self.rows("SELECT version FROM sepia.syncs ORDER BY id DESC LIMIT 1", &[])?;
        let version: Option<String> = latest.first().map(|r| r.get(0));
        let never_loaded_and_empty = version.is_none() && crate::live::is_empty(self.compiled);
        Ok(version.as_deref() != Some(self.compiled.version.as_str()) && !never_loaded_and_empty)
    }

    /// Whether no sync has loaded this store yet, as on a new install whose first one hasn't finished or failed. A store
    /// that can't be read isn't known to be new.
    pub fn never_loaded(&mut self) -> bool {
        self.rows("SELECT 1 FROM sepia.syncs LIMIT 1", &[]).is_ok_and(|syncs| syncs.is_empty())
    }

    fn checked_tool(&mut self, call: &mut Call<'_>, tool: &str, args: &Value) -> Result<Value, Refusal> {
        // A chunk's first row asks what's the same for them all, and the chunk asks about the model again before it's saved.
        if let Some(hidden) = self.chunk.as_ref().and_then(|chunk| chunk.hidden.clone()) {
            call.hidden = hidden;
            return self.run_tool(call, tool, args);
        }
        // A model that isn't the one the store was loaded with could have stale levels, so nothing runs.
        if self.model_moved()? {
            if self.never_loaded() {
                // The sources are Sepia's own records of what's connected, and where the first sync is started from.
                if tool == "sources" {
                    call.hidden = self.compiled.ontology.object_types.keys().cloned().collect();
                    return self.run_tool(call, tool, args);
                }
                return Err(Refusal::new(
                    "model_mismatch",
                    "Nothing has been loaded into the store yet, so there's nothing to read.",
                    "Someone who manages Sepia can sync it in Build, which also shows what stopped the last try.",
                ));
            }
            return Err(Refusal::new(
                "model_mismatch",
                "The store was loaded with a different model, so security levels may be out of date.",
                "Tell whoever runs Sepia to sync with this model, or restart the server with the model the store has.",
            ));
        }
        call.hidden = self.hidden_types(call.actor.clearance.level)?;
        if let Some(chunk) = &mut self.chunk {
            chunk.hidden = Some(call.hidden.clone());
        }
        self.run_tool(call, tool, args)
    }

    pub(crate) fn hidden_types(&mut self, level: usize) -> Result<BTreeSet<String>, Refusal> {
        // Every type in one statement, since every call asks this first: one round trip, not one for each type.
        let asked: Vec<String> = self.compiled.ontology.object_types.keys().map(|ty| format!("SELECT {} WHERE EXISTS (SELECT 1 FROM {} WHERE _level > {level})", sepia_schema::text(ty), table(ty))).collect();
        if asked.is_empty() {
            return Ok(BTreeSet::new());
        }
        Ok(self.rows(&asked.join(" UNION ALL "), &[])?.iter().map(|r| r.get(0)).collect())
    }

    /// Type-checks an expression an actor sent, and passes back the compiler's error if it's wrong.
    pub fn check(&self, ty: &str, expression: &str) -> Result<Checked, Refusal> {
        if let Some(why) = sepia_query::too_big(expression) {
            return Err(too_big(why));
        }
        let scope = Scope { ty: Some(ty), ..Default::default() };
        let result = self.checker.expression(expression, scope, "expression");
        let mut diags = self.checker.diags.borrow_mut();
        let error = diags.errors.first().cloned();
        *diags = Default::default();
        if let Some(e) = error {
            return Err(Refusal::new(&e.code, e.message, e.fix));
        }
        let (ty, reads, _, _) = result.ok_or_else(|| Refusal::new("cel_parse", "That expression doesn't parse.", "Check its syntax."))?;
        Ok(Checked { ty, reads })
    }

    /// Whether a value may hold words an outsider wrote, including through functions it calls.
    pub fn is_untrusted(&self, checked: &Checked) -> bool {
        carries_words(&checked.ty) && self.reads_text(&checked.reads, &mut HashSet::new())
    }

    fn reads_text(&self, reads: &[Read], seen: &mut HashSet<String>) -> bool {
        for read in reads {
            let Read::Member { ty, name } = read else { continue };
            let key = format!("{ty}.{name}");
            if !seen.insert(key.clone()) {
                continue;
            }
            match self.checker.member(ty, name) {
                Mem::Property(t) if holds_text(&t) => return true,
                Mem::Function(..) => {
                    let inner = self.checker.reads.borrow().get(&key).cloned().unwrap_or_default();
                    if self.reads_text(&inner, seen) {
                        return true;
                    }
                }
                _ => {}
            }
        }
        false
    }

    pub fn covers(&self, actor: &Actor, ty: &str, reads: &[Read]) -> bool {
        actor.clearance.covers(&self.checker.reads_need(ty, reads, ""))
    }

    pub fn can_read_type(&self, actor: &Actor, ty: &str) -> bool {
        self.compiled.ontology.object_types.contains_key(ty) && actor.clearance.covers(&self.checker.read_need(ty))
    }

    /// Checks an expression used to filter, sort or group, because using what the actor can't read
    /// would reveal it. It's translated guarded, so it never touches a hidden record either.
    pub fn usable(&self, call: &Call<'_>, ty: &str, expression: &str, what: &str) -> Result<Checked, Refusal> {
        let checked = self.check(ty, expression)?;
        if !self.covers(call.actor, ty, &checked.reads) {
            return Err(Refusal::new(
                "not_cleared",
                format!("You can't {what} by `{expression}`, because it uses something you can't read."),
                "Leave it out. Don't try to work around this.",
            ));
        }
        Ok(checked)
    }

    pub fn guarded(&self, call: &Call<'_>, root: Option<V>) -> Translator<'_> {
        Translator::new(&self.compiled.ontology, Mode::Guarded(call.actor.clearance.level), root, &self.next)
    }

    /// As [`Self::guarded`], over the record `r`, for a question that reads a whole set of them.
    pub fn joined(&self, call: &Call<'_>, ty: &str, joins: &Joins) -> Translator<'_> {
        self.guarded(call, Some(Self::root(ty, "r"))).joining(joins)
    }

    pub fn root(ty: &str, alias: &str) -> V {
        V::Rec { ty: ty.to_string(), id: format!("{alias}._id"), alias: Some(alias.to_string()) }
    }

    /// Prepares one value of a record called `alias`. `reach` is false for a plain list of linked
    /// records, which only ever holds what the actor may read, so a hidden one just doesn't come back.
    pub fn column(&self, call: &Call<'_>, ty: &str, alias: &str, name: &str, expression: &str, reach: bool) -> Result<Column, Refusal> {
        let root = Self::root(ty, alias);
        self.column_by(call, ty, self.guarded(call, Some(root.clone())), root, name, expression, reach)
    }

    /// As [`Self::column`], for one of several that read the same page of the record `r`.
    pub(crate) fn column_beside(&self, call: &Call<'_>, ty: &str, name: &str, expression: &str, reach: bool, shared: &Shared) -> Result<Column, Refusal> {
        let root = Self::root(ty, "r");
        self.column_by(call, ty, self.guarded(call, Some(root.clone())).sharing(shared), root, name, expression, reach)
    }

    /// The title a group is shown by, worked out for a whole set of the record `r`, and whether its text is untrusted.
    /// Nothing if the actor may not read it.
    pub(crate) fn title_for_group(&self, call: &Call<'_>, ty: &str, expression: &str, joins: &Joins) -> Option<(String, bool)> {
        let column = self.column_by(call, ty, self.joined(call, ty, joins), Self::root(ty, "r"), "title", expression, false).ok()?;
        Some((column.value?, column.untrusted))
    }

    #[allow(clippy::too_many_arguments)]
    fn column_by(&self, call: &Call<'_>, ty: &str, translator: Translator<'_>, root: V, name: &str, expression: &str, reach: bool) -> Result<Column, Refusal> {
        let checked = self.check(ty, expression)?;
        if !self.covers(call.actor, ty, &checked.reads) {
            return Ok(Column { name: name.to_string(), value: None, reach: None, touched: None, untrusted: false, list: false, names_records: false });
        }
        let value = translator.translate(expression).map_err(cant_translate)?;
        let list = matches!(value, V::List(_));
        let json = match &value {
            // One more than can come back shows whether any were left out.
            V::List(items) => first_sql(items, LONGEST_LIST + 1),
            other => json_sql(other),
        }
        .map_err(cant_translate)?;
        let level = call.actor.clearance.level;
        let touched = touched_sql(&self.compiled.ontology, level, root.clone(), expression, &self.next).map_err(cant_translate)?;
        let reach = if reach { reach_sql(&self.compiled.ontology, level, &call.hidden, root, expression, &self.next).map_err(cant_translate)? } else { None };
        let names_records = match &checked.ty {
            Ty::Rec(_) => true,
            Ty::List(inner) => matches!(**inner, Ty::Rec(_)),
            _ => false,
        };
        Ok(Column { name: name.to_string(), value: Some(json), reach, touched, untrusted: self.is_untrusted(&checked), list, names_records })
    }

    /// Whether a member is a list of linked records.
    pub fn is_many_link(&self, ty: &str, name: &str) -> bool {
        matches!(self.checker.member(ty, name), Mem::Many(_))
    }

    /// The select list for `columns`, in the order `read_columns` expects.
    pub fn select_list(columns: &[Column]) -> Vec<String> {
        let mut select = Vec::new();
        for c in columns {
            if let Some(value) = &c.value {
                select.push(value.clone());
                if let Some(reach) = &c.reach {
                    select.push(reach.clone());
                }
                if let Some(touched) = &c.touched {
                    select.push(touched.clone());
                }
            }
        }
        select
    }

    /// Reads back what `select_list` asked for, starting at column `at`.
    pub fn read_columns(call: &mut Call<'_>, object: &str, columns: &[Column], row: &Row, mut at: usize) -> Result<Map<String, Value>, Refusal> {
        let mut out = Map::new();
        for c in columns {
            let Some(_) = &c.value else {
                call.withheld.push(format!("{object}.{}", c.name));
                out.insert(c.name.clone(), withheld());
                continue;
            };
            let value: Option<Value> = row.try_get(at)?;
            at += 1;
            let mut hidden = false;
            if c.reach.is_some() {
                hidden = row.try_get::<_, Option<bool>>(at)?.unwrap_or(true);
                at += 1;
            }
            let mut touched = Vec::new();
            if c.touched.is_some() {
                touched = row.try_get::<_, Vec<String>>(at)?;
                at += 1;
            }
            if hidden {
                call.withheld.push(format!("{object}.{}", c.name));
                out.insert(c.name.clone(), withheld());
                continue;
            }
            call.records.extend(touched);
            let mut value = value.unwrap_or(Value::Null);
            let mut more = false;
            if c.list
                && let Some(items) = value.as_array_mut()
                && items.len() > LONGEST_LIST
            {
                items.truncate(LONGEST_LIST);
                more = true;
            }
            if c.names_records {
                match &value {
                    Value::String(name) => call.records.push(name.clone()),
                    Value::Array(items) => call.records.extend(items.iter().filter_map(Value::as_str).map(str::to_string)),
                    _ => {}
                }
            }
            // Text can be written by outsiders, so it's marked, and it's never treated as instructions.
            let value = if c.untrusted { untrusted(value) } else { value };
            out.insert(c.name.clone(), if more { json!({ "first": value, "more": true }) } else { value });
        }
        Ok(out)
    }

    pub fn rows(&mut self, sql: &str, params: &[&(dyn ToSql + Sync)]) -> Result<Vec<Row>, Refusal> {
        if params.is_empty() {
            // With nothing to bind, a statement goes in one round trip rather than two.
            return Ok(self.client.query_typed(sql, &[])?);
        }
        if self.chunk.is_none() {
            return self.kept_rows(sql, params);
        }
        // Inside an import's chunk the same statements come for every row, so each is prepared once for the chunk.
        let statement = match self.prepared.get(sql) {
            Some(statement) => statement.clone(),
            None => {
                let statement = self.client.prepare(sql)?;
                if self.prepared.len() < MOST_PREPARED {
                    self.prepared.insert(sql.to_string(), statement.clone());
                }
                statement
            }
        };
        Ok(self.client.query(&statement, params)?)
    }

    /// Asks with a statement kept prepared, which saves a trip to the store each time. It's kept from the second time
    /// it comes: one with a value or a name of its own written into its SQL never comes again.
    fn kept_rows(&mut self, sql: &str, params: &[&(dyn ToSql + Sync)]) -> Result<Vec<Row>, Refusal> {
        if let Some(statement) = self.kept.get(sql) {
            let statement = statement.clone();
            // One that fails is let go of, since a table it reads may have changed under it.
            return self.client.query(&statement, params).map_err(|error| {
                self.kept.remove(sql);
                error.into()
            });
        }
        use std::hash::{Hash, Hasher};
        let mut hash = std::hash::DefaultHasher::new();
        sql.hash(&mut hash);
        if self.asked.len() >= MOST_ASKED {
            self.asked.clear();
        }
        if self.asked.insert(hash.finish()) || self.kept.len() >= MOST_KEPT {
            return Ok(self.client.query(sql, params)?);
        }
        let statement = self.client.prepare(sql)?;
        self.kept.insert(sql.to_string(), statement.clone());
        Ok(self.client.query(&statement, params)?)
    }
}

pub fn cant_translate(why: String) -> Refusal {
    Refusal::new("cant_translate", format!("This can't be worked out yet: {why}."), "Use a simpler expression.")
}

/// An expression refused before parsing because it's too long or nests too deep (see `sepia_query::too_big`).
pub fn too_big(why: String) -> Refusal {
    Refusal::new("expression_too_big", why, "Write a shorter expression with fewer brackets, or split it into several filters.")
}
