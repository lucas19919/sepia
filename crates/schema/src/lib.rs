//! The store's tables, shared by the worker that writes them and the engine that reads them.

use postgres::GenericClient;
use sepia_ontology::model::{Bindings, Ontology, Property, Raise};
use sepia_ontology::sql;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;

pub mod apps;
pub mod carry;
pub mod changes;
pub mod documents;
pub mod events;
pub mod meaning;
pub mod merges;
pub mod parts;
pub mod public;
pub mod review;
pub mod transforms;
pub mod waits;

pub fn ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

pub fn text(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}

pub fn table(ty: &str) -> String {
    format!("objects.{}", ident(ty))
}

/// The types Sepia owns: those no binding fills, so no source holds their records and only actions write them. A sync
/// never reads, rewrites or marks them as missing, and nothing can put back what an action wrote to them.
pub fn owned_types(ont: &Ontology, bindings: Option<&Bindings>) -> std::collections::BTreeSet<String> {
    let bound: std::collections::BTreeSet<&str> = bindings.iter().flat_map(|b| &b.bindings).map(|b| b.object_type.as_str()).collect();
    ont.object_types.keys().filter(|ty| !bound.contains(ty.as_str())).cloned().collect()
}

fn pg_type(ty: &str) -> &'static str {
    match ty {
        "integer" => "bigint",
        "decimal" => "numeric",
        "boolean" => "boolean",
        "date" => "date",
        "timestamp" => "timestamptz",
        "list" => "jsonb",
        _ => "text",
    }
}

/// Money is two columns, because the spec keeps an amount and a currency together.
pub fn columns_of(name: &str, p: &Property) -> Vec<(String, &'static str)> {
    if p.ty == "money" {
        vec![(format!("{name}__amount"), "numeric"), (format!("{name}__currency"), "text")]
    } else {
        vec![(name.to_string(), pg_type(&p.ty))]
    }
}

/// One change to the system tables, run once on each store and recorded in `sepia.migrations` in the same transaction.
pub struct Migration {
    pub number: i32,
    pub name: &'static str,
    pub sql: &'static str,
}

impl Migration {
    /// The SHA-256 of its statements, with line endings as LF so every checkout gives the same. The store keeps it, so
    /// a migration edited after a store ran it is noticed.
    pub fn sha256(&self) -> String {
        format!("{:x}", Sha256::digest(self.sql.replace("\r\n", "\n").as_bytes()))
    }
}

/// The store's migrations, in the order they run. Each is a file in `crates/schema/migrations`, named after its number
/// and name.
///
/// A new table, column or index comes as a new file, numbered one past the last, and a new entry at the end of this
/// list. A migration that has been merged is never edited, because stores that have run it won't run it again: the
/// store keeps its hash and stops with an error if it changes, and `crates/worker/tests/migrations.rs` pins the hash of
/// each one.
///
/// A migration keeps the previous version of Sepia working on the store, because a server that's already running
/// carries on after a newer worker migrates it. So it only adds tables, columns that may be null or have a default, and
/// indexes that aren't unique. It never drops, renames or retypes anything, and adds no constraint, unique index or
/// trigger to a table that exists, because the previous version's writes could break on it. It runs inside a
/// transaction and is recorded in it, so it doesn't begin, commit or roll back one, doesn't change a setting beyond it
/// (`SET` without `LOCAL`, `RESET`, `DISCARD`), and doesn't use `CONCURRENTLY`.
///
/// The tests look for the common ways of breaking these rules, and review checks each migration against them. The
/// transaction rules are looked for in every migration, and the rest in every one after the first, which is the
/// script from before migrations were counted.
pub const MIGRATIONS: &[Migration] = &[
    Migration {
        number: 1,
        name: "system_tables",
        sql: include_str!("../migrations/0001_system_tables.sql"),
    },
    Migration {
        number: 2,
        name: "roles",
        sql: include_str!("../migrations/0002_roles.sql"),
    },
    Migration {
        number: 3,
        name: "saved_work",
        sql: include_str!("../migrations/0003_saved_work.sql"),
    },
    Migration {
        number: 4,
        name: "comments",
        sql: include_str!("../migrations/0004_comments.sql"),
    },
    Migration {
        number: 5,
        name: "step_times",
        sql: include_str!("../migrations/0005_step_times.sql"),
    },
    Migration {
        number: 6,
        name: "visits",
        sql: include_str!("../migrations/0006_visits.sql"),
    },
    Migration {
        number: 7,
        name: "mail",
        sql: include_str!("../migrations/0007_mail.sql"),
    },
    Migration {
        number: 8,
        name: "view_reads",
        sql: include_str!("../migrations/0008_view_reads.sql"),
    },
    Migration {
        number: 9,
        name: "known_world",
        sql: include_str!("../migrations/0009_known_world.sql"),
    },
    Migration {
        number: 10,
        name: "agent_room",
        sql: include_str!("../migrations/0010_agent_room.sql"),
    },
    Migration {
        number: 11,
        name: "mail_replies",
        sql: include_str!("../migrations/0011_mail_replies.sql"),
    },
    Migration {
        number: 12,
        name: "channel_posts",
        sql: include_str!("../migrations/0012_channel_posts.sql"),
    },
    Migration {
        number: 13,
        name: "investigations",
        sql: include_str!("../migrations/0013_investigations.sql"),
    },
    Migration {
        number: 14,
        name: "model_releases",
        sql: include_str!("../migrations/0014_model_releases.sql"),
    },
    Migration {
        number: 15,
        name: "source_checks",
        sql: include_str!("../migrations/0015_source_checks.sql"),
    },
    Migration {
        number: 16,
        name: "first_admin",
        sql: include_str!("../migrations/0016_first_admin.sql"),
    },
    Migration {
        number: 17,
        name: "gaps",
        sql: include_str!("../migrations/0017_gaps.sql"),
    },
    Migration {
        number: 18,
        name: "board_shares",
        sql: include_str!("../migrations/0018_board_shares.sql"),
    },
    Migration {
        number: 19,
        name: "watches",
        sql: include_str!("../migrations/0019_watches.sql"),
    },
    Migration {
        number: 20,
        name: "holdouts",
        sql: include_str!("../migrations/0020_holdouts.sql"),
    },
    Migration {
        number: 21,
        name: "exports",
        sql: include_str!("../migrations/0021_exports.sql"),
    },
    Migration {
        number: 22,
        name: "duplicates",
        sql: include_str!("../migrations/0022_duplicates.sql"),
    },
    Migration {
        number: 23,
        name: "pings",
        sql: include_str!("../migrations/0023_pings.sql"),
    },
    Migration {
        number: 24,
        name: "matches",
        sql: include_str!("../migrations/0024_matches.sql"),
    },
    Migration {
        number: 25,
        name: "discord",
        sql: include_str!("../migrations/0025_discord.sql"),
    },
    Migration {
        number: 26,
        name: "teams",
        sql: include_str!("../migrations/0026_teams.sql"),
    },
    Migration {
        number: 27,
        name: "sign_in_sources",
        sql: include_str!("../migrations/0027_sign_in_sources.sql"),
    },
    Migration {
        number: 28,
        name: "channel_guards",
        sql: include_str!("../migrations/0028_channel_guards.sql"),
    },
    Migration {
        number: 29,
        name: "written_words",
        sql: include_str!("../migrations/0029_written_words.sql"),
    },
    Migration {
        number: 30,
        name: "endpoint_compartments",
        sql: include_str!("../migrations/0030_endpoint_compartments.sql"),
    },
    Migration {
        number: 31,
        name: "audit_never_truncated",
        sql: include_str!("../migrations/0031_audit_never_truncated.sql"),
    },
    Migration {
        number: 32,
        name: "chat_choices",
        sql: include_str!("../migrations/0032_chat_choices.sql"),
    },
    Migration {
        number: 33,
        name: "source_logins",
        sql: include_str!("../migrations/0033_source_logins.sql"),
    },
    Migration {
        number: 34,
        name: "sealed_keys",
        sql: include_str!("../migrations/0034_sealed_keys.sql"),
    },
    Migration {
        number: 35,
        name: "documents",
        sql: include_str!("../migrations/0035_documents.sql"),
    },
    Migration {
        number: 36,
        name: "feedback_and_trained_level",
        sql: include_str!("../migrations/0036_feedback_and_trained_level.sql"),
    },
    Migration {
        number: 37,
        name: "evals",
        sql: include_str!("../migrations/0037_evals.sql"),
    },
    Migration {
        number: 38,
        name: "fine_tune_studio",
        sql: include_str!("../migrations/0038_fine_tune_studio.sql"),
    },
    Migration {
        number: 39,
        name: "languages",
        sql: include_str!("../migrations/0039_languages.sql"),
    },
    Migration {
        number: 40,
        name: "email_threads",
        sql: include_str!("../migrations/0040_email_threads.sql"),
    },
    Migration {
        number: 41,
        name: "custom_apps",
        sql: include_str!("../migrations/0041_custom_apps.sql"),
    },
    Migration {
        number: 42,
        name: "attachments",
        sql: include_str!("../migrations/0042_attachments.sql"),
    },
    Migration {
        number: 43,
        name: "app_drafts",
        sql: include_str!("../migrations/0043_app_drafts.sql"),
    },
    Migration {
        number: 44,
        name: "finalized_documents",
        sql: include_str!("../migrations/0044_finalized_documents.sql"),
    },
    Migration {
        number: 45,
        name: "public_links",
        sql: include_str!("../migrations/0045_public_links.sql"),
    },
    Migration {
        number: 46,
        name: "undo_windows",
        sql: include_str!("../migrations/0046_undo_windows.sql"),
    },
    Migration {
        number: 47,
        name: "invites",
        sql: include_str!("../migrations/0047_invites.sql"),
    },
    Migration {
        number: 48,
        name: "sync_cursors",
        sql: include_str!("../migrations/0048_sync_cursors.sql"),
    },
    Migration {
        number: 49,
        name: "transform_runs",
        sql: include_str!("../migrations/0049_transform_runs.sql"),
    },
    Migration {
        number: 50,
        name: "agent_evals",
        sql: include_str!("../migrations/0050_agent_evals.sql"),
    },
    Migration {
        number: 51,
        name: "audit_chain",
        sql: include_str!("../migrations/0051_audit_chain.sql"),
    },
    Migration {
        number: 52,
        name: "directory",
        sql: include_str!("../migrations/0052_directory.sql"),
    },
    Migration {
        number: 53,
        name: "erasure",
        sql: include_str!("../migrations/0053_erasure.sql"),
    },
    Migration {
        number: 54,
        name: "packs",
        sql: include_str!("../migrations/0054_packs.sql"),
    },
    Migration {
        number: 55,
        name: "private_peers",
        sql: include_str!("../migrations/0055_private_peers.sql"),
    },
    Migration {
        number: 56,
        name: "build_tools",
        sql: include_str!("../migrations/0056_build_tools.sql"),
    },
    Migration {
        number: 57,
        name: "managed",
        sql: include_str!("../migrations/0057_managed.sql"),
    },
    Migration {
        number: 58,
        name: "managed_mail",
        sql: include_str!("../migrations/0058_managed_mail.sql"),
    },
    Migration {
        number: 59,
        name: "email_workspace",
        sql: include_str!("../migrations/0059_email_workspace.sql"),
    },
    Migration {
        number: 60,
        name: "service_accounts",
        sql: include_str!("../migrations/0060_service_accounts.sql"),
    },
    Migration {
        number: 61,
        name: "run_quotes",
        sql: include_str!("../migrations/0061_run_quotes.sql"),
    },
    Migration {
        number: 62,
        name: "person_names",
        sql: include_str!("../migrations/0062_person_names.sql"),
    },
    Migration {
        number: 63,
        name: "imported_runs",
        sql: include_str!("../migrations/0063_imported_runs.sql"),
    },
    Migration {
        number: 64,
        name: "dropped_files",
        sql: include_str!("../migrations/0064_dropped_files.sql"),
    },
    Migration {
        number: 65,
        name: "search_without_accents",
        sql: include_str!("../migrations/0065_search_without_accents.sql"),
    },
    Migration {
        number: 66,
        name: "home_layouts",
        sql: include_str!("../migrations/0066_home_layouts.sql"),
    },
    Migration {
        number: 67,
        name: "connections_of",
        sql: include_str!("../migrations/0067_connections_of.sql"),
    },
    Migration {
        number: 68,
        name: "passage_search",
        sql: include_str!("../migrations/0068_passage_search.sql"),
    },
    Migration {
        number: 69,
        name: "files_read",
        sql: include_str!("../migrations/0069_files_read.sql"),
    },
    Migration {
        number: 70,
        name: "document_records",
        sql: include_str!("../migrations/0070_document_records.sql"),
    },
    Migration {
        number: 71,
        name: "sign_ins_asked",
        sql: include_str!("../migrations/0071_sign_ins_asked.sql"),
    },
    Migration {
        number: 72,
        name: "scans",
        sql: include_str!("../migrations/0072_scans.sql"),
    },
    Migration {
        number: 73,
        name: "facts",
        sql: include_str!("../migrations/0073_facts.sql"),
    },
    Migration {
        number: 74,
        name: "app_files",
        sql: include_str!("../migrations/0074_app_files.sql"),
    },
    Migration {
        number: 75,
        name: "joined_changes",
        sql: include_str!("../migrations/0075_joined_changes.sql"),
    },
    Migration {
        number: 76,
        name: "quick_reads",
        sql: include_str!("../migrations/0076_quick_reads.sql"),
    },
    Migration {
        number: 77,
        name: "role_clearance",
        sql: include_str!("../migrations/0077_role_clearance.sql"),
    },
    Migration {
        number: 78,
        name: "links_back",
        sql: include_str!("../migrations/0078_links_back.sql"),
    },
];

/// Two processes starting at once take this lock before migrating, so only one of them runs each migration.
pub const MIGRATION_LOCK: i64 = 7364922;

/// How long a migration waits for a table another connection holds, such as one a running sync is writing to. Every
/// read of that table queues behind the migration while it waits, so it gives up rather than wait for the sync.
pub const LOCK_WAIT_SECONDS: u32 = 10;

/// The record of migrations. It's made by the runner, not a migration, because it has to exist before the first one is
/// recorded, so its shape is settled here and doesn't change.
const MIGRATIONS_TABLE: &str = "CREATE SCHEMA IF NOT EXISTS sepia;
CREATE TABLE IF NOT EXISTS sepia.migrations (
    number integer PRIMARY KEY,
    name text NOT NULL,
    sha256 text NOT NULL,
    ran_at timestamptz NOT NULL DEFAULT now()
);";

/// Every migration the store has run, in order, or none for a store from before migrations were counted or with the
/// record emptied. It looks for the table before reading it, because a query on a table that isn't there would fail,
/// and a failed query ends the transaction it's in. Both queries only read.
fn ran<C: GenericClient>(client: &mut C) -> Result<Vec<Ran>, postgres::Error> {
    if !client.query_one("SELECT to_regclass('sepia.migrations') IS NOT NULL", &[])?.try_get::<_, bool>(0)? {
        return Ok(Vec::new());
    }
    let rows = client.query("SELECT number, name, sha256 FROM sepia.migrations ORDER BY number", &[])?;
    rows.iter().map(|r| Ok(Ran { number: r.try_get(0)?, name: r.try_get(1)?, sha256: r.try_get(2)? })).collect()
}

/// A migration the store has run, as it recorded it.
struct Ran {
    number: i32,
    name: String,
    sha256: String,
}

/// Why the store couldn't be brought up to date, and what to do about it.
#[derive(Debug)]
pub struct UpgradeError {
    message: String,
    fix: String,
}

impl UpgradeError {
    fn new(message: String, fix: &str) -> Self {
        Self { message, fix: fix.to_string() }
    }

    pub fn message(&self) -> &str {
        &self.message
    }

    pub fn fix(&self) -> &str {
        &self.fix
    }
}

impl std::fmt::Display for UpgradeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} {}", self.message, self.fix)
    }
}

impl Error for UpgradeError {}

/// The classes of error whose message never quotes a stored value: connections, transaction state, conflicts with
/// other transactions, resources, objects in use, operators and features. Any other class, such as a data error, a
/// broken constraint or a PL/pgSQL `RAISE`, is described only by its code and what it was on. So are names in a
/// statement (class 42), because a cast of stored text to a table, type or function, or SQL a `DO` block builds from
/// stored text, puts that text in the message. Only a missing privilege is shown from that class.
const SHOWN_CLASSES: &[&str] = &["08", "25", "40", "53", "55", "57", "0A"];
const SHOWN_CODES: &[&str] = &["42501"];

/// What went wrong in the store, without the parts that can quote a stored value. The store's own log has the whole
/// error.
fn what_failed(e: &postgres::Error) -> String {
    let Some(db) = e.as_db_error() else { return e.to_string() };
    let code = db.code().code();
    let shown = SHOWN_CLASSES.contains(&&code[..2]) || SHOWN_CODES.contains(&code);
    let mut out = if shown { db.message().to_string() } else { "an error".to_string() };
    if let Some(table) = db.table() {
        out.push_str(&format!(" on {}.{table}", db.schema().unwrap_or("?")));
    }
    if let Some(column) = db.column() {
        out.push_str(&format!(", column {column}"));
    }
    if let Some(constraint) = db.constraint() {
        out.push_str(&format!(", constraint {constraint}"));
    }
    format!("{out} (SQLSTATE {code})")
}

/// An error that comes from another connection holding what a migration needs, such as a sync that's running: it
/// waited too long for a lock, or the two were deadlocked.
fn in_use(e: &postgres::Error) -> bool {
    use postgres::error::SqlState;
    e.code().is_some_and(|code| *code == SqlState::LOCK_NOT_AVAILABLE || *code == SqlState::T_R_DEADLOCK_DETECTED)
}

const STOP_SYNCS: &str = "Stop syncs and anything else writing to the store, then start again.";

fn waited(what: &str) -> UpgradeError {
    UpgradeError::new(
        format!("{what} waited more than {LOCK_WAIT_SECONDS} seconds for a table another connection is using, such as a running sync, or was deadlocked with it."),
        STOP_SYNCS,
    )
}

fn unreadable(e: &postgres::Error) -> UpgradeError {
    if in_use(e) {
        return waited("Reading which migrations the store has run");
    }
    UpgradeError::new(
        format!("Can't read which migrations the store has run: {}.", what_failed(e)),
        "Check the store is running and this login can create tables in its database.",
    )
}

fn start(e: postgres::Error) -> UpgradeError {
    if in_use(&e) {
        return waited("Starting to upgrade the store");
    }
    UpgradeError::new(
        format!("Can't start upgrading the store: {}.", what_failed(&e)),
        "Check the store is running and this login can create schemas and tables in its database.",
    )
}

fn failed(m: &Migration, e: &postgres::Error) -> UpgradeError {
    if in_use(e) {
        let mut error = waited(&format!("Migration {} ({})", m.number, m.name));
        error.message.push_str(" It was rolled back, so the store is as it was before it.");
        return error;
    }
    UpgradeError::new(
        format!("Migration {} ({}) failed: {}. It was rolled back, so the store is as it was before it.", m.number, m.name, what_failed(e)),
        "Fix what the error names, in the store or in the migration if it isn't merged yet, then start again. The store's own log has the whole error.",
    )
}

/// What to do with a dev store that ran a migration from a branch that was never merged, or an earlier draft of one.
const MAKE_IT_AGAIN: &str = "If this is a dev store that ran a migration that was never merged, or an earlier draft of one, make it again: drop its database, create it empty, and start again.";

/// Checks a migration the store has run is the same one this version of Sepia has under that number.
fn matches(ran: &Ran, migrations: &[Migration]) -> Result<(), UpgradeError> {
    let Some(ours) = migrations.iter().find(|m| m.number == ran.number) else {
        return Err(UpgradeError::new(
            format!("The store has run migration {} ({}), which this version of Sepia doesn't have.", ran.number, ran.name),
            &format!("Run the version of Sepia that upgraded the store, or a newer one. {MAKE_IT_AGAIN}"),
        ));
    };
    if ours.name != ran.name {
        return Err(UpgradeError::new(
            format!("The store ran `{}` as migration {}, but this version of Sepia's migration {} is `{}`.", ran.name, ran.number, ran.number, ours.name),
            &format!("Two migrations were given the same number. Renumber the one merged second to one past the last, then start again. {MAKE_IT_AGAIN}"),
        ));
    }
    if ours.sha256() != ran.sha256 {
        return Err(UpgradeError::new(
            format!("Migration {} ({}) has changed since this store ran it.", ran.number, ran.name),
            &format!("If it's merged, put it back as it was and make the change as a new migration numbered one past the last. {MAKE_IT_AGAIN}"),
        ));
    }
    Ok(())
}

/// Why a program couldn't connect to the store, and what to do about it.
#[derive(Debug)]
pub struct ConnectError {
    message: String,
    fix: String,
}

impl ConnectError {
    pub fn message(&self) -> &str {
        &self.message
    }

    pub fn fix(&self) -> &str {
        &self.fix
    }
}

impl std::fmt::Display for ConnectError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} {}", self.message, self.fix)
    }
}

impl Error for ConnectError {}

/// Connects to the store, with an error that says why it couldn't and what to check. Unless the connection string says
/// otherwise, connecting gives up after 10 seconds, and a connection whose network goes quiet is noticed within about a
/// minute rather than the quarter of an hour TCP takes on its own.
pub fn connect_store(store: &str) -> Result<postgres::Client, ConnectError> {
    let check = "Check Postgres is running, and that the address and login given with --store or SEPIA_STORE are right.";
    // A connection string that doesn't parse is never quoted, since it may hold the password.
    let mut config: postgres::Config = store.parse().map_err(|_| ConnectError {
        message: "The connection string given with --store or SEPIA_STORE isn't valid.".to_string(),
        fix: "Check its spelling. Put a value with spaces in single quotes, or in a postgres:// address, percent-encode it.".to_string(),
    })?;
    if config.get_connect_timeout().is_none() {
        config.connect_timeout(std::time::Duration::from_secs(10));
    }
    if config.get_tcp_user_timeout().is_none() {
        config.tcp_user_timeout(std::time::Duration::from_secs(60));
    }
    if config.get_keepalives_idle() == std::time::Duration::from_secs(2 * 60 * 60) {
        config.keepalives_idle(std::time::Duration::from_secs(30));
    }
    if config.get_keepalives_interval().is_none() {
        config.keepalives_interval(std::time::Duration::from_secs(10));
    }
    let mut client = config.connect(postgres::NoTls).map_err(|e| {
        // The classes of error that come while connecting, signing in or choosing the database hold no stored value,
        // so their message is shown, and any other only by its code.
        let (message, fix) = match e.as_db_error() {
            Some(db) if db.code().code().starts_with("53") => (
                format!("Can't connect to the store: {}.", db.message()),
                "Wait for some of its connections to close, or raise max_connections in Postgres.",
            ),
            Some(db) if ["08", "28", "3D", "57"].contains(&&db.code().code()[..2]) => (format!("Can't connect to the store: {}.", db.message()), check),
            Some(db) => (format!("Can't connect to the store (SQLSTATE {}).", db.code().code()), check),
            None => (format!("Can't connect to the store: {e}."), check),
        };
        ConnectError { message, fix: fix.to_string() }
    })?;
    // Postgres doesn't compile Sepia's queries to machine code. A rule whose functions nest is one long statement, and
    // compiling it takes longer than running it.
    client.batch_execute("SET jit = off").map_err(|e| ConnectError { message: format!("The connection to the store broke while it was being set up: {e}."), fix: check.to_string() })?;
    Ok(client)
}

/// Brings the system tables up to the latest of `MIGRATIONS`, and otherwise leaves them alone. See `migrate`.
pub fn ensure_system_tables<C: GenericClient>(client: &mut C) -> Result<(), UpgradeError> {
    migrate(client, MIGRATIONS)
}

/// Runs the migrations the store hasn't run yet, in order, after checking the ones it has run are this version's.
///
/// A store that's up to date costs two small queries, which only read. Running a migration's statements on a table that
/// exists takes a lock on it until the transaction ends, even when they change nothing, and a sync runs in one long
/// transaction, so every read would wait to write its audit row. A program calls this once as it starts, not in a
/// loop: see `Engine::connect`.
///
/// Each migration runs in its own transaction, or a savepoint when `client` is already in one, and is recorded in it.
/// A migration has no time limit, but waits at most `LOCK_WAIT_SECONDS` for a table another connection holds. The
/// advisory lock is taken before looking again at what has run, so a second process waits and then finds nothing to
/// do. That second look needs read committed, which its own transaction asks for. Inside a caller's transaction that
/// isn't read committed it would see what had run before the lock was taken, so it stops with an error instead.
///
/// Inside a transaction, as `ensure_schema` is in a sync, a migration holds its locks until that transaction ends. So
/// every program migrates on its own connection first, and only finds nothing to do there. Never call this on a
/// `Client` inside a transaction begun with a plain `BEGIN`, because its own `COMMIT` would end that transaction.
pub fn migrate<C: GenericClient>(client: &mut C, migrations: &[Migration]) -> Result<(), UpgradeError> {
    let latest = migrations.last().map_or(0, |m| m.number);
    let already = ran(client).map_err(|e| unreadable(&e))?;
    for r in &already {
        matches(r, migrations)?;
    }
    if already.last().map_or(0, |r| r.number) >= latest {
        return Ok(());
    }
    loop {
        let mut txn = client.transaction().map_err(start)?;
        // Allowed in a savepoint only when the caller's transaction is read committed already.
        if let Err(e) = txn.batch_execute("SET TRANSACTION ISOLATION LEVEL READ COMMITTED;") {
            if e.code() != Some(&postgres::error::SqlState::ACTIVE_SQL_TRANSACTION) {
                return Err(start(e));
            }
            return Err(UpgradeError::new(
                format!("Can't upgrade the store inside a transaction that isn't read committed, because it wouldn't see a migration another process had just run: {}.", what_failed(&e)),
                "Upgrade the store on a connection of its own first, before beginning that transaction.",
            ));
        }
        // The time limits are put back before the end, because inside a caller's transaction they'd last until it ends.
        // Postgres 16 and before have no transaction_timeout, so it's read as missing there and left alone.
        let before = txn
            .query_one("SELECT current_setting('statement_timeout'), current_setting('lock_timeout'), current_setting('transaction_timeout', true)", &[])
            .map_err(start)?;
        let (statement_timeout, lock_timeout, transaction_timeout): (String, String, Option<String>) = (before.get(0), before.get(1), before.get(2));
        // Waiting for another process's migration has no limit, whatever the login's own settings say.
        let no_limits = if transaction_timeout.is_some() { "SET LOCAL transaction_timeout = 0;" } else { "" };
        txn.batch_execute(&format!("SET LOCAL statement_timeout = 0; SET LOCAL lock_timeout = 0; {no_limits}")).map_err(start)?;
        txn.execute("SELECT pg_advisory_xact_lock($1)", &[&MIGRATION_LOCK]).map_err(start)?;
        txn.batch_execute(&format!("SET LOCAL lock_timeout = '{LOCK_WAIT_SECONDS}s'; {MIGRATIONS_TABLE}")).map_err(start)?;
        let done = ran(&mut txn).map_err(|e| unreadable(&e))?;
        for r in &done {
            matches(r, migrations)?;
        }
        let last = done.last().map_or(0, |r| r.number);
        let next = migrations.iter().find(|m| m.number > last);
        if let Some(next) = next {
            txn.batch_execute(next.sql).map_err(|e| failed(next, &e))?;
            txn.execute("INSERT INTO sepia.migrations (number, name, sha256) VALUES ($1, $2, $3)", &[&next.number, &next.name, &next.sha256()])
                .map_err(|e| failed(next, &e))?;
        }
        txn.execute(
            "SELECT set_config('statement_timeout', $1, true), set_config('lock_timeout', $2, true),
                 CASE WHEN $3::text IS NOT NULL THEN set_config('transaction_timeout', $3, true) END",
            &[&statement_timeout, &lock_timeout, &transaction_timeout],
        )
        .map_err(start)?;
        match next {
            Some(next) => txn.commit().map_err(|e| failed(next, &e))?,
            None => return txn.commit().map_err(start),
        }
    }
}

/// Creates or extends each type's table. It only adds: removing or retyping a column needs a real
/// migration, which comes with comparing versions, so that's an error for now.
pub fn ensure_schema<C: GenericClient>(txn: &mut C, ont: &Ontology) -> Result<(), Box<dyn Error>> {
    ensure_system_tables(txn)?;
    for (ty, t) in &ont.object_types {
        let base = ont.levels.iter().position(|l| *l == t.security.read.level).unwrap_or(0);
        txn.batch_execute(&format!(
            "CREATE TABLE IF NOT EXISTS {table} (
                _id text PRIMARY KEY,
                _source text,
                _sources jsonb,
                _offered jsonb,
                _level integer NOT NULL DEFAULT {base},
                _source_missing boolean NOT NULL DEFAULT false,
                _quarantined boolean NOT NULL DEFAULT false,
                _first_sync bigint NOT NULL,
                _last_change bigint NOT NULL
            );",
            table = table(ty),
        ))?;
        // What the table has already, looked up once, because altering a table locks it, and a sync mustn't hold up reads.
        let there: BTreeMap<String, String> =
            txn.query("SELECT column_name::text, data_type::text FROM information_schema.columns WHERE table_schema = 'objects' AND table_name = $1", &[&ty])?.iter().map(|r| (r.get(0), r.get(1))).collect();
        let indexes: BTreeSet<String> = txn.query("SELECT indexname::text FROM pg_indexes WHERE schemaname = 'objects' AND tablename = $1", &[&ty])?.iter().map(|r| r.get(0)).collect();
        // A store from before a record could have several sources.
        if !there.contains_key("_sources") {
            txn.batch_execute(&format!("ALTER TABLE {} ADD COLUMN _sources jsonb;", table(ty)))?;
        }
        // What each source holds for a merged record, added the way `_sources` was.
        if !there.contains_key("_offered") {
            txn.batch_execute(&format!("ALTER TABLE {} ADD COLUMN _offered jsonb;", table(ty)))?;
        }
        let index = format!("{ty}__level");
        if !indexes.contains(&index) {
            txn.batch_execute(&format!("CREATE INDEX {} ON {} (_level);", ident(&index), table(ty)))?;
        }
        // A question that follows links finds each record by its id, one at a time. The primary key compares ids by the
        // language's rules on the way down, which a hash doesn't, so it finds them in about half the time.
        let by_id = format!("{ty}__by_id");
        if !indexes.contains(&by_id) {
            txn.batch_execute(&format!("CREATE INDEX {} ON {} USING hash (_id);", ident(&by_id), table(ty)))?;
        }
        for (name, p) in &t.properties {
            for (column, kind) in columns_of(name, p) {
                match there.get(&column) {
                    None => txn.batch_execute(&format!("ALTER TABLE {} ADD COLUMN {} {kind};", table(ty), ident(&column)))?,
                    Some(found) => {
                        let same = match kind {
                            "timestamptz" => found == "timestamp with time zone",
                            other => found == other,
                        };
                        if !same {
                            return Err(format!("{ty}.{column} is {found} in the store but {kind} in the model. Changing a type needs a migration, which isn't built yet.").into());
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

/// A `from` raise: the record follows the level of whatever its link leads to.
struct FromLink {
    parent: String,
    /// The type that declares the link, and the name it's declared under.
    owner: String,
    declared: String,
    /// The column of `sepia.links` holding the following record's id, and the parent's.
    near: &'static str,
    far: &'static str,
}

impl FromLink {
    /// A condition on `sepia.links l` for this link's rows, naming the type at the `to` end, so Postgres can use
    /// the index on (to_type, to_id) when it looks a row up by its `to_id`.
    fn rows(&self, follower: &str) -> String {
        let to_type = if self.near == "to_id" { follower } else { &self.parent };
        format!("l.from_type = {} AND l.link = {} AND l.to_type = {}", text(&self.owner), text(&self.declared), text(to_type))
    }
}

/// How one type's records get their level: an expression over a record `t`, and the joins it needs.
struct LevelRule {
    ty: String,
    level: String,
    /// The joins for working out every record of the type at once.
    joins: String,
    /// The same joins, for one record at a time.
    lateral: String,
    from: Vec<FromLink>,
    /// A condition reads the date or the time, so a record's level can change without the record changing.
    reads_the_clock: bool,
}

fn level_rules(ont: &Ontology) -> Result<Vec<LevelRule>, Box<dyn Error>> {
    level_rules_with(ont, true)
}

/// The level rules, with a held floor one past the top when `holding`, or at its own level otherwise: what a record
/// needs from those it's held for.
fn level_rules_with(ont: &Ontology, holding: bool) -> Result<Vec<LevelRule>, Box<dyn Error>> {
    let level_of = |name: &str| ont.levels.iter().position(|l| l == name).unwrap_or(0);
    let mut rules = Vec::new();
    for (ty, t) in &ont.object_types {
        let base = level_of(&t.security.read.level);
        let mut rule = LevelRule { ty: ty.clone(), level: base.to_string(), joins: String::new(), lateral: String::new(), from: Vec::new(), reads_the_clock: false };
        for (i, raise) in t.security.raise.iter().enumerate() {
            match raise {
                Raise::When { when, to } => {
                    let condition = sql::translate(ont, ty, when, &|c| format!("t.{}", ident(c)))
                        .map_err(|why| format!("{ty}: can't run a raise condition, so the sync stops: {why}"))?;
                    rule.reads_the_clock |= condition.contains("CURRENT_DATE") || condition.contains("CURRENT_TIMESTAMP");
                    rule.level = format!("GREATEST({}, CASE WHEN COALESCE({condition}, TRUE) THEN {} ELSE {base} END)", rule.level, level_of(to));
                }
                Raise::From { link } => {
                    let from = if let Some(l) = t.links.get(link) {
                        FromLink { parent: l.to.clone(), owner: ty.clone(), declared: link.clone(), near: "from_id", far: "to_id" }
                    } else {
                        let found = ont.object_types.iter().find_map(|(owner, other)| {
                            other.links.iter().find(|(_, l)| l.to == *ty && l.inverse == *link).map(|(name, _)| (owner.clone(), name.clone()))
                        });
                        let Some((owner, declared)) = found else { continue };
                        FromLink { parent: owner.clone(), owner, declared, near: "to_id", far: "from_id" }
                    };
                    let (near, far, parent_table, rows) = (from.near, from.far, table(&from.parent), from.rows(ty));
                    rule.joins.push_str(&format!(
                        " LEFT JOIN (SELECT l.{near} AS id, MAX(p._level) AS level FROM sepia.links l JOIN {parent_table} p ON p._id = l.{far}
                           WHERE {rows} GROUP BY 1) f{i} ON f{i}.id = t._id",
                    ));
                    rule.lateral.push_str(&format!(
                        " LEFT JOIN LATERAL (SELECT MAX(p._level) AS level FROM sepia.links l JOIN {parent_table} p ON p._id = l.{far}
                           WHERE {rows} AND l.{near} = t._id) f{i} ON TRUE",
                    ));
                    rule.level = format!("GREATEST({}, COALESCE(f{i}.level, {base}))", rule.level);
                    rule.from.push(from);
                }
            }
        }
        // A merge never lowers what a record needs: it stays at least at the level of each record folded into it.
        rule.joins.push_str(&format!(
            " LEFT JOIN (SELECT m.into_id AS id, MAX(m.level) AS level FROM sepia.merges m WHERE m.object_type = {} GROUP BY 1) fl ON fl.id = t._id",
            text(ty)
        ));
        rule.lateral.push_str(&format!(" LEFT JOIN LATERAL (SELECT MAX(m.level) AS level FROM sepia.merges m WHERE m.object_type = {} AND m.into_id = t._id) fl ON TRUE", text(ty)));
        rule.level = format!("GREATEST({}, COALESCE(fl.level, {base}))", rule.level);
        // A floor Sepia set, such as the level of the mailbox a thread was filed from. One held for some people only
        // is one past the top level, so no clearance reads it but through what checks who it's held for.
        let held = if holding { ont.levels.len().to_string() } else { "lf.level".to_string() };
        rule.joins.push_str(&format!(
            " LEFT JOIN (SELECT lf.object_id AS id, MAX(CASE WHEN lf.held THEN {held} ELSE lf.level END) AS level FROM sepia.level_floors lf WHERE lf.object_type = {} GROUP BY 1) ff ON ff.id = t._id",
            text(ty)
        ));
        rule.lateral.push_str(&format!(
            " LEFT JOIN LATERAL (SELECT MAX(CASE WHEN lf.held THEN {held} ELSE lf.level END) AS level FROM sepia.level_floors lf WHERE lf.object_type = {} AND lf.object_id = t._id) ff ON TRUE",
            text(ty)
        ));
        rule.level = format!("GREATEST({}, COALESCE(ff.level, {base}))", rule.level);
        rules.push(rule);
    }
    Ok(rules)
}

/// The level a record held for some readers needs from them, such as a thread in a personal mailbox: its level as
/// worked out, with each held floor at its own level rather than one past the top. `None` when there's no such record.
pub fn open_level<C: GenericClient>(client: &mut C, ont: &Ontology, ty: &str, id: &str) -> Result<Option<i32>, Box<dyn Error>> {
    let Some(rule) = level_rules_with(ont, false)?.into_iter().find(|r| r.ty == ty) else { return Ok(None) };
    let row = client.query_opt(&format!("SELECT ({})::int FROM {} t{} WHERE t._id = $1", rule.level, table(ty), rule.lateral), &[&id])?;
    Ok(row.map(|r| r.get(0)))
}

/// Works out each record's security level and stores it, so reads only compare values. A condition
/// that gives null counts as raised, and one that can't be run stops the sync, so it fails closed. A
/// record is only written if its level changes, so a sync with nothing new writes nothing.
///
/// Each change of level goes into the history as `_level`, at the same time as the values that caused it: the sync's
/// when `sync` names one, and otherwise this transaction's. That's how a read of the record as it stood on a date
/// knows when it was above the reader, so nothing it held then shows.
pub fn apply_levels<C: GenericClient>(txn: &mut C, ont: &Ontology, sync: Option<i64>) -> Result<i64, Box<dyn Error>> {
    let updates: Vec<String> = level_rules(ont)?
        .iter()
        .map(|r| {
            format!(
                "WITH moved AS (
                     UPDATE {target} c SET _level = n.level FROM (SELECT t._id, t._level AS was, {level} AS level FROM {target} t{joins}) n
                     WHERE c._id = n._id AND c._level IS DISTINCT FROM n.level
                     RETURNING c._id, n.was, n.level
                 )
                 {log} FROM moved",
                target = table(&r.ty),
                level = r.level,
                joins = r.joins,
                log = level_history(&r.ty, sync),
            )
        })
        .collect();
    // `from` chains can be several links long, so this repeats until nothing moves.
    let mut changed = 0;
    for _ in 0..=ont.object_types.len() {
        let mut this_pass = 0;
        for update in &updates {
            this_pass += txn.execute(update, &[])? as i64;
        }
        changed += this_pass;
        if this_pass == 0 {
            break;
        }
    }
    Ok(changed)
}

/// Works out the levels of `records` and of every record that follows one whose level moves, in this transaction, and
/// gives how many moved. The rest had the right level before the change that names these, so it gives the same levels as
/// [`apply_levels`] when they're the records it wrote and both ends of each link it made or took away. A level that
/// follows the date or the time moves with the next sync, as it does between any two.
pub fn apply_levels_to<C: GenericClient>(txn: &mut C, ont: &Ontology, records: &BTreeSet<(String, String)>) -> Result<i64, Box<dyn Error>> {
    let rules = level_rules(ont)?;
    let mut due: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for (ty, id) in records {
        due.entry(ty.clone()).or_default().insert(id.clone());
    }
    let mut changed = 0;
    // `from` links form no cycle, so it settles within as many rounds as there are types.
    for _ in 0..=rules.len() {
        let mut moved: BTreeMap<&str, Vec<String>> = BTreeMap::new();
        for r in &rules {
            let Some(ids) = due.get(&r.ty) else { continue };
            let ids: Vec<&String> = ids.iter().collect();
            let rows = txn.query(
                &format!(
                    "WITH worked AS (SELECT t._id, t._level AS was, {level} AS level FROM {target} t{lateral} WHERE t._id = ANY($1)),
                          moved AS (UPDATE {target} c SET _level = n.level FROM worked n WHERE c._id = n._id AND c._level IS DISTINCT FROM n.level RETURNING c._id, n.was, n.level),
                          logged AS ({log} FROM moved)
                     SELECT _id FROM moved",
                    level = r.level,
                    target = table(&r.ty),
                    lateral = r.lateral,
                    log = level_history(&r.ty, None),
                ),
                &[&ids],
            )?;
            if !rows.is_empty() {
                changed += rows.len() as i64;
                moved.insert(&r.ty, rows.iter().map(|row| row.get(0)).collect());
            }
        }
        if moved.is_empty() {
            return Ok(changed);
        }
        // Whatever follows a record that moved is due next.
        due = BTreeMap::new();
        for r in &rules {
            for from in &r.from {
                let Some(ids) = moved.get(from.parent.as_str()) else { continue };
                let rows = txn.query(&format!("SELECT DISTINCT l.{} FROM sepia.links l WHERE {} AND l.{} = ANY($1)", from.near, from.rows(&r.ty), from.far), &[ids])?;
                due.entry(r.ty.clone()).or_default().extend(rows.iter().map(|row| row.get::<_, String>(0)));
            }
        }
    }
    Ok(changed + apply_levels(txn, ont, None)?)
}

/// The records a transaction changed since a line of the history, with both ends of each link it made or took away.
pub fn changed_since<C: GenericClient>(txn: &mut C, ont: &Ontology, line: i64) -> Result<BTreeSet<(String, String)>, postgres::Error> {
    let rows = txn.query_typed(
        "SELECT DISTINCT object_type, object_id, CASE WHEN property LIKE 'link:%' THEN substr(property, 6) END, CASE WHEN property LIKE 'link:%' THEN COALESCE(new_value, old_value) #>> '{}' END
         FROM sepia.history WHERE id > $1",
        &[(&line, postgres::types::Type::INT8)],
    )?;
    let mut out = BTreeSet::new();
    for row in rows {
        let (ty, id, link, far): (String, String, Option<String>, Option<String>) = (row.get(0), row.get(1), row.get(2), row.get(3));
        if let (Some(link), Some(far)) = (link, far)
            && let Some(l) = ont.object_types.get(&ty).and_then(|t| t.links.get(&link))
        {
            out.insert((l.to.clone(), far));
        }
        out.insert((ty, id));
    }
    Ok(out)
}

/// The start of a statement that writes each record in `moved` whose level changed into the history, at the time of
/// `sync`, or of this transaction when there's none.
fn level_history(ty: &str, sync: Option<i64>) -> String {
    let (sync_id, at) = match sync {
        Some(sync) => (sync.to_string(), "NULL"),
        None => ("NULL".to_string(), "now()"),
    };
    format!(
        "INSERT INTO sepia.history (sync_id, object_type, object_id, property, old_value, new_value, source, at)
         SELECT {sync_id}, {}, _id, '_level', to_jsonb(was), to_jsonb(level), 'sepia', {at}",
        text(ty),
    )
}

/// What working levels out after a sync did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Levels {
    /// Records whose level moved.
    pub changed: i64,
    /// Records whose level was worked out, counting a record again each round it comes up.
    pub checked: i64,
    /// Whether it worked out every record, rather than only what the sync changed.
    pub everything: bool,
}

/// Works out the levels of only what sync `sync` changed, and gives the same levels as [`apply_levels`]. What it
/// works out: the records the sync wrote, the records whose `from` link it changed, every record of a type whose raise
/// reads the date or the time, and then, round by round, the records that follow one whose level moved.
///
/// That's the same as working out everything as long as the stored levels were right before the sync. They are,
/// because every sync and every action works levels out in the same transaction as its change. `from` links form no
/// cycle, so it settles within as many rounds as there are types. If it ever didn't, it works out everything.
pub fn apply_levels_since<C: GenericClient>(txn: &mut C, ont: &Ontology, sync: i64) -> Result<Levels, Box<dyn Error>> {
    let rules = level_rules(ont)?;
    txn.batch_execute(
        "DROP TABLE IF EXISTS level_due; CREATE TEMP TABLE level_due (ty text NOT NULL, id text NOT NULL) ON COMMIT DROP;
         DROP TABLE IF EXISTS level_moved; CREATE TEMP TABLE level_moved (ty text NOT NULL, id text NOT NULL) ON COMMIT DROP;",
    )?;
    for r in &rules {
        let written = if r.reads_the_clock { "TRUE".to_string() } else { format!("t._last_change = {sync}") };
        txn.batch_execute(&format!("INSERT INTO level_due SELECT {}, t._id FROM {} t WHERE {written}", text(&r.ty), table(&r.ty)))?;
        // History holds each link the sync added or removed, under the type that declares it, with the far
        // record's id as its value. A record at either end may follow the other.
        for from in &r.from {
            let id = if from.near == "from_id" { "h.object_id" } else { "COALESCE(h.new_value, h.old_value) #>> '{}'" };
            txn.batch_execute(&format!(
                "INSERT INTO level_due SELECT {}, {id} FROM sepia.history h WHERE h.sync_id = {sync} AND h.object_type = {} AND h.property = {}",
                text(&r.ty),
                text(&from.owner),
                text(&format!("link:{}", from.declared)),
            ))?;
        }
    }
    let mut levels = Levels { changed: 0, checked: 0, everything: false };
    for _ in 0..=rules.len() {
        let due: i64 = txn.query_one("SELECT count(*) FROM (SELECT DISTINCT ty, id FROM level_due) d", &[])?.get(0);
        if due == 0 {
            return Ok(levels);
        }
        levels.checked += due;
        txn.batch_execute("TRUNCATE level_moved")?;
        for r in &rules {
            let (target, ty_text) = (table(&r.ty), text(&r.ty));
            levels.changed += txn.execute(
                &format!(
                    "WITH due AS (SELECT DISTINCT id FROM level_due WHERE ty = {ty_text}),
                          worked AS (SELECT t._id, t._level AS was, {level} AS level FROM {target} t JOIN due d ON d.id = t._id{lateral}),
                          moved AS (UPDATE {target} c SET _level = n.level FROM worked n WHERE c._id = n._id AND c._level IS DISTINCT FROM n.level RETURNING c._id, n.was, n.level),
                          logged AS ({log} FROM moved)
                     INSERT INTO level_moved SELECT {ty_text}, _id FROM moved",
                    level = r.level,
                    lateral = r.lateral,
                    log = level_history(&r.ty, Some(sync)),
                ),
                &[],
            )? as i64;
        }
        txn.batch_execute("TRUNCATE level_due")?;
        // Whatever follows a record that moved is due next.
        for r in &rules {
            for from in &r.from {
                txn.batch_execute(&format!(
                    "INSERT INTO level_due SELECT {}, l.{near} FROM level_moved m JOIN sepia.links l ON {rows} AND l.{far} = m.id WHERE m.ty = {}",
                    text(&r.ty),
                    text(&from.parent),
                    near = from.near,
                    far = from.far,
                    rows = from.rows(&r.ty),
                ))?;
            }
        }
    }
    let changed = apply_levels(txn, ont, Some(sync))?;
    Ok(Levels { changed: levels.changed + changed, checked: levels.checked, everything: true })
}
