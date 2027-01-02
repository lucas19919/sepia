//! The store's numbered migrations: a new store gets them all, a store made before they were counted upgrades and
//! keeps its rows, a store that's up to date is left alone, and two processes starting at once don't collide. Needs
//! the store from `docker compose up` in `deploy/`.

use crate::store;
use postgres::{Client, NoTls};
use sepia_schema::{LOCK_WAIT_SECONDS, MIGRATIONS, MIGRATION_LOCK, Migration, ensure_system_tables, migrate};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Barrier};

/// An empty database of its own, dropped when the test ends.
struct Store {
    name: String,
    dsn: String,
}

impl Store {
    fn new() -> Self {
        let (name, dsn) = store::empty("migrations");
        Self { name, dsn }
    }

    fn client(&self) -> Client {
        Client::connect(&self.dsn, NoTls).unwrap()
    }
}

impl Drop for Store {
    fn drop(&mut self) {
        store::drop(&self.name);
    }
}

fn recorded(client: &mut Client) -> Vec<(i32, String)> {
    client.query("SELECT number, name FROM sepia.migrations ORDER BY number", &[]).unwrap().iter().map(|r| (r.get(0), r.get(1))).collect()
}

fn every_migration() -> Vec<(i32, String)> {
    MIGRATIONS.iter().map(|m| (m.number, m.name.to_string())).collect()
}

fn has_column(client: &mut Client, table: &str, column: &str) -> bool {
    client
        .query_opt(
            "SELECT 1 FROM information_schema.columns WHERE table_schema = 'sepia' AND table_name = $1 AND column_name = $2",
            &[&table, &column],
        )
        .unwrap()
        .is_some()
}

const OLD_ROWS: &str = r#"
INSERT INTO sepia.model_versions (version, language, model) VALUES ('v1', '0.1', '{}');
INSERT INTO sepia.syncs (version, stats) VALUES ('v1', '{"rows": 2}');
INSERT INTO sepia.history (sync_id, object_type, object_id, property, old_value, new_value, source) VALUES
    (1, 'Supplier', 'erp:1', 'name', NULL, '"Acme"', 'erp'),
    (1, 'Supplier', 'erp:1', 'rating', '4', '5', 'erp');
INSERT INTO sepia.links (from_type, link, from_id, to_type, to_id) VALUES ('Order', 'supplier', 'O1', 'Supplier', 'erp:1');
INSERT INTO sepia.actors (id, kind, level, token_hash) VALUES ('ana', 'person', 'internal', 'hash-of-ana');
INSERT INTO sepia.audit (actor_id, level, compartments, model_version, tool, args, outcome, records, withheld, millis)
    VALUES ('ana', 1, '{}', 'v1', 'get_object', '{}', 'ok', '{erp:1}', '{}', 3);
"#;

/// The hash of every migration. A new migration adds its line here, and once it's merged the line never changes, because
/// stores that ran it won't run it again.
const PINNED: &[(i32, &str)] = &[
    (1, "e3a647a0856dcedc870bf694768c86d5d446ccff8bf5c553e4e9b2408e0add9d"),
    (2, "2dd0a134d958fb18dd225ed0d0831aab85653dd20fcca0384efb9c1d752dc1c8"),
    (3, "9c931c6f2f463e3b1ca3f6d70f71396c0e9c9010498099e5e3f114480095ac5f"),
    (4, "3eef01fdc756668ad1bc9ab4bfad3b1a5907c898e2d3583e930dc635f9979d21"),
];

/// A migration's statements, each as its words in upper case with its commas and brackets, leaving out comments, string literals, quoted names and
/// dollar-quoted bodies, such as a function's, whose own `BEGIN` and `END` don't start or end a transaction. A
/// `BEGIN ATOMIC ... END` body stays inside the statement that defines it.
fn statements(sql: &str) -> Vec<Vec<String>> {
    let chars: Vec<char> = sql.chars().collect();
    let mut out: Vec<Vec<String>> = Vec::new();
    let mut words: Vec<String> = Vec::new();
    let mut word = String::new();
    let (mut atomic, mut cases) = (0usize, 0usize);
    let flush = |word: &mut String, words: &mut Vec<String>, atomic: &mut usize, cases: &mut usize| {
        if word.is_empty() {
            return;
        }
        let w = word.to_ascii_uppercase();
        word.clear();
        if w == "ATOMIC" && words.last().is_some_and(|last| last == "BEGIN") {
            *atomic += 1;
        } else if *atomic > 0 && w == "CASE" {
            *cases += 1;
        } else if *atomic > 0 && w == "END" {
            if *cases > 0 {
                *cases -= 1;
            } else {
                *atomic -= 1;
            }
        }
        words.push(w);
    };
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        if c == '-' && next == Some('-') {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            continue;
        }
        if c == '/' && next == Some('*') {
            // Block comments nest in Postgres.
            let mut depth = 0;
            while i < chars.len() {
                if chars[i] == '/' && chars.get(i + 1) == Some(&'*') {
                    depth += 1;
                    i += 2;
                } else if chars[i] == '*' && chars.get(i + 1) == Some(&'/') {
                    depth -= 1;
                    i += 2;
                    if depth == 0 {
                        break;
                    }
                } else {
                    i += 1;
                }
            }
            flush(&mut word, &mut words, &mut atomic, &mut cases);
            continue;
        }
        if c == '\'' || c == '"' {
            // A string, or with `E` before it one where a backslash escapes, or a quoted name. A doubled quote is one.
            let escapes = c == '\'' && word.eq_ignore_ascii_case("e");
            if escapes {
                word.clear();
            }
            flush(&mut word, &mut words, &mut atomic, &mut cases);
            i += 1;
            while i < chars.len() {
                if escapes && chars[i] == '\\' {
                    i += 2;
                } else if chars[i] == c && chars.get(i + 1) == Some(&c) {
                    i += 2;
                } else if chars[i] == c {
                    i += 1;
                    break;
                } else {
                    i += 1;
                }
            }
            words.push(if c == '"' { "\"name\"".to_string() } else { "'text'".to_string() });
            continue;
        }
        if c == '$' && word.is_empty() {
            let mut j = i + 1;
            while j < chars.len() && (chars[j].is_ascii_alphanumeric() || chars[j] == '_') {
                j += 1;
            }
            let tag: String = chars[i + 1..j].iter().collect();
            if j < chars.len() && chars[j] == '$' && !tag.starts_with(|c: char| c.is_ascii_digit()) {
                let quote: Vec<char> = format!("${tag}$").chars().collect();
                let mut k = j + 1;
                while k + quote.len() <= chars.len() && chars[k..k + quote.len()] != quote[..] {
                    k += 1;
                }
                assert!(k + quote.len() <= chars.len(), "a migration opens ${tag}$ and never closes it");
                i = k + quote.len();
                words.push("$body$".to_string());
                continue;
            }
        }
        if c.is_alphanumeric() || c == '_' || (c == '$' && !word.is_empty()) {
            word.push(c);
        } else {
            flush(&mut word, &mut words, &mut atomic, &mut cases);
            if c == ';' && atomic == 0 && !words.is_empty() {
                out.push(std::mem::take(&mut words));
            } else if c == ',' || c == '(' || c == ')' {
                words.push(c.to_string());
            }
        }
        i += 1;
    }
    flush(&mut word, &mut words, &mut atomic, &mut cases);
    if !words.is_empty() {
        out.push(words);
    }
    out
}

/// The statements a migration mustn't have: ones that would begin, end or split the transaction it runs in, change a
/// setting beyond it, or can't run in a transaction at all.
fn not_allowed(sql: &str) -> Vec<String> {
    const FIRST: &[&str] = &["BEGIN", "START", "COMMIT", "END", "ROLLBACK", "ABORT", "SAVEPOINT", "RELEASE", "PREPARE", "RESET", "DISCARD", "VACUUM"];
    statements(sql)
        .into_iter()
        .filter(|words| {
            let first = words[0].as_str();
            let second = words.get(1).map(String::as_str);
            FIRST.contains(&first)
                || (first == "SET" && !matches!(second, Some("LOCAL") | Some("CONSTRAINTS")))
                || words.iter().any(|w| w == "CONCURRENTLY")
        })
        .map(|words| words.join(" "))
        .collect()
}

#[test]
fn what_a_migration_mustnt_do_is_found() {
    for bad in [
        "BEGIN",
        "start transaction",
        "/* a note */ COMMIT",
        "end",
        "ROLLBACK",
        "SET lock_timeout = 0",
        "SET SESSION statement_timeout = 0",
        "RESET ALL",
        "DISCARD ALL",
        "CREATE INDEX CONCURRENTLY t_x ON t (x)",
    ] {
        assert_eq!(not_allowed(&format!("CREATE TABLE t (x integer);\n{bad};\nCREATE TABLE u (x integer);")).len(), 1, "{bad}");
    }
    let allowed = r#"
CREATE FUNCTION f() RETURNS trigger AS $$
BEGIN
    RETURN NULL;
END;
$$ LANGUAGE plpgsql;
CREATE FUNCTION g() RETURNS integer LANGUAGE sql BEGIN ATOMIC SELECT 1; SELECT CASE WHEN true THEN 1 END; END;
INSERT INTO t VALUES ('a; COMMIT'), ('$a$'), ('it''s; END'), (E'it\'s; END');
SET LOCAL lock_timeout = '1s';
SET CONSTRAINTS ALL DEFERRED;
-- COMMIT;
/* ROLLBACK; /* nested */ COMMIT; */
SELECT "COMMIT" FROM t;
SELECT $1, a$b FROM t;
"#;
    assert_eq!(not_allowed(allowed), Vec::<String>::new());
    assert_eq!(statements(allowed).len(), 7, "{:#?}", statements(allowed));
}

/// The statements of a migration that could break the previous version of Sepia, still running against the store:
/// dropping, renaming, retyping or replacing anything, or adding a constraint, unique index or trigger the previous
/// version's writes could fail on. A new table may have any constraints, since nothing writes to it yet. This finds the
/// common ways, and review checks each migration for the rest.
fn breaks_the_previous_version(sql: &str) -> Vec<String> {
    const IN_ALTER_TABLE: &[&str] = &[
        "DROP", "RENAME", "TYPE", "CONSTRAINT", "CHECK", "UNIQUE", "REFERENCES", "FOREIGN", "PRIMARY", "EXCLUDE", "GENERATED", "IDENTITY",
        "TRIGGER", "POLICY", "SECURITY", "SCHEMA",
    ];
    statements(sql)
        .into_iter()
        .filter(|words| {
            let starts = |prefix: &[&str]| words.len() >= prefix.len() && words.iter().zip(prefix).all(|(a, b)| a == b);
            // What a CREATE makes, past OR REPLACE, UNIQUE and CONSTRAINT.
            let made = words.iter().skip(1).find(|w| !["OR", "REPLACE", "UNIQUE", "CONSTRAINT"].contains(&w.as_str()));
            let creates = starts(&["CREATE"])
                && (starts(&["CREATE", "OR", "REPLACE"])
                    || starts(&["CREATE", "UNIQUE"])
                    || made.is_some_and(|m| ["TRIGGER", "RULE", "POLICY", "EVENT"].contains(&m.as_str())));
            // Each clause of an ALTER TABLE on its own, split at the commas outside brackets, so a NOT NULL in one
            // isn't let off by a DEFAULT in another.
            let mut clauses: Vec<Vec<&str>> = vec![Vec::new()];
            let mut depth = 0;
            for w in words.iter().skip(2) {
                match w.as_str() {
                    "(" => depth += 1,
                    ")" => depth -= 1,
                    "," if depth == 0 => {
                        clauses.push(Vec::new());
                        continue;
                    }
                    _ => {}
                }
                clauses.last_mut().unwrap().push(w);
            }
            let alters_table = starts(&["ALTER", "TABLE"])
                && clauses.iter().any(|clause| {
                    let has = |w: &str| clause.contains(&w);
                    IN_ALTER_TABLE.iter().any(|w| has(w)) || (has("NOT") && has("NULL") && !has("DEFAULT"))
                });
            starts(&["DROP"]) || starts(&["TRUNCATE"]) || starts(&["ALTER", "DOMAIN"]) || words.iter().any(|w| w == "RENAME") || creates || alters_table
        })
        .map(|words| words.join(" "))
        .collect()
}

/// Triggers read by hand and found safe for the previous version: each a migration's number and the trigger's name.
const REVIEWED_TRIGGERS: &[(i32, &str)] = &[];

/// Whether a statement `breaks_the_previous_version` found is a trigger read by hand for this migration.
fn reviewed_trigger(number: i32, statement: &str) -> bool {
    REVIEWED_TRIGGERS.iter().any(|(n, name)| *n == number && statement.starts_with(&format!("CREATE OR REPLACE TRIGGER {name} BEFORE TRUNCATE ")))
}

/// The migrations after the first whose `DO` blocks were read by hand, because the checks can't look inside one.
const REVIEWED_DO_BLOCKS: &[i32] = &[];

/// A migration's `DO` blocks, which run code the checks above can't read.
fn do_blocks(sql: &str) -> Vec<String> {
    statements(sql).into_iter().filter(|words| words[0] == "DO").map(|words| words.join(" ")).collect()
}

#[test]
fn a_do_block_is_found() {
    assert_eq!(do_blocks("CREATE TABLE t (x integer);\nDO $$ BEGIN EXECUTE 'DROP TABLE t'; END $$;").len(), 1);
    assert_eq!(do_blocks("CREATE TABLE t (x integer); COMMENT ON TABLE t IS 'DO this';").len(), 0);
}

#[test]
fn what_would_break_the_previous_version_is_found() {
    for bad in [
        "DROP TABLE sepia.old",
        "ALTER TABLE sepia.audit RENAME COLUMN via TO way",
        "ALTER TABLE sepia.audit ALTER COLUMN millis TYPE bigint",
        "ALTER TABLE sepia.audit DROP COLUMN via",
        "ALTER TABLE sepia.audit ADD CONSTRAINT short CHECK (millis < 1000)",
        "ALTER TABLE sepia.audit ADD COLUMN team text REFERENCES sepia.teams (id)",
        "ALTER TABLE sepia.audit ADD COLUMN seen boolean NOT NULL",
        "ALTER TABLE sepia.audit ALTER COLUMN via SET NOT NULL",
        "CREATE UNIQUE INDEX audit_once ON sepia.audit (actor_id, at)",
        "CREATE TRIGGER audit_more BEFORE INSERT ON sepia.audit FOR EACH ROW EXECUTE FUNCTION f()",
        "CREATE OR REPLACE TRIGGER audit_more BEFORE INSERT ON sepia.audit FOR EACH ROW EXECUTE FUNCTION f()",
        "ALTER TABLE sepia.audit ENABLE ROW LEVEL SECURITY",
        "ALTER TABLE sepia.audit ADD COLUMN team text NOT NULL, ADD COLUMN seen boolean DEFAULT false",
        "ALTER TABLE sepia.audit ADD CONSTRAINT one_at_a_time EXCLUDE USING gist (actor_id WITH =)",
        "ALTER TABLE sepia.audit SET SCHEMA archive",
        "ALTER TABLE sepia.audit ADD COLUMN n bigint GENERATED ALWAYS AS IDENTITY",
        "ALTER DOMAIN sepia.level ADD CHECK (VALUE > 0)",
        "CREATE OR REPLACE CONSTRAINT TRIGGER audit_more AFTER INSERT ON sepia.audit FOR EACH ROW EXECUTE FUNCTION f()",
        "CREATE OR REPLACE FUNCTION sepia.audit_is_append_only() RETURNS trigger AS $$ BEGIN RETURN NULL; END; $$ LANGUAGE plpgsql",
    ] {
        assert_eq!(breaks_the_previous_version(&format!("{bad};")).len(), 1, "{bad}");
    }
    let allowed = "CREATE TABLE sepia.new (id text PRIMARY KEY, n integer NOT NULL CHECK (n > 0), owner text REFERENCES sepia.actors (id));
ALTER TABLE sepia.audit ADD COLUMN IF NOT EXISTS seen boolean NOT NULL DEFAULT false;
ALTER TABLE sepia.audit ADD COLUMN IF NOT EXISTS note text, ADD COLUMN IF NOT EXISTS kind text NOT NULL DEFAULT 'call';
CREATE FUNCTION sepia.note_it() RETURNS trigger AS $$ BEGIN RETURN NEW; END; $$ LANGUAGE plpgsql;
CREATE INDEX IF NOT EXISTS audit_seen ON sepia.audit (seen);
COMMENT ON COLUMN sepia.audit.note IS 'DROP TABLE x; ALTER TABLE y ADD CONSTRAINT z CHECK (false)';";
    assert_eq!(breaks_the_previous_version(allowed), Vec::<String>::new());
}

#[test]
fn the_migrations_are_numbered_in_order_and_each_is_a_file() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../schema/migrations");
    let mut files: Vec<String> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    files.sort();
    let expected: Vec<String> = MIGRATIONS.iter().map(|m| format!("{:04}_{}.sql", m.number, m.name)).collect();
    assert_eq!(files, expected, "each file in crates/schema/migrations needs an entry in MIGRATIONS, numbered one past the last");
    for (i, m) in MIGRATIONS.iter().enumerate() {
        assert_eq!(m.number, i as i32 + 1, "migrations are numbered 1, 2, 3 and so on, with no gaps");
        assert!(
            !m.name.is_empty() && m.name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_'),
            "migration {}'s name is lower case letters, digits and underscores",
            m.number
        );
        assert_eq!(
            not_allowed(m.sql),
            Vec::<String>::new(),
            "migration {} begins or ends a transaction, changes a setting beyond it, or uses CONCURRENTLY, but it runs inside a transaction and is recorded in it. Take those statements out, or use SET LOCAL.",
            m.number
        );
        // The first is the script from before migrations were counted. It made every table, constraint and trigger the
        // store had, and runs again on stores that already have them, so it's only held to the transaction rules.
        if m.number > 1 {
            assert!(
                do_blocks(m.sql).is_empty() || REVIEWED_DO_BLOCKS.contains(&m.number),
                "migration {} has a DO block, which neither check can look inside. Write it as plain statements, or have it reviewed by hand and add its number to REVIEWED_DO_BLOCKS.",
                m.number
            );
            assert_eq!(
                breaks_the_previous_version(m.sql).into_iter().filter(|s| !reviewed_trigger(m.number, s)).collect::<Vec<_>>(),
                Vec::<String>::new(),
                "migration {} could break the previous version of Sepia, which keeps running against the store until it's restarted. Only add tables, columns that may be null or have a default, and indexes that aren't unique.",
                m.number
            );
        }
        let pinned = PINNED.iter().find(|(n, _)| *n == m.number).map(|(_, hash)| *hash);
        assert_eq!(
            pinned,
            Some(m.sha256().as_str()),
            "migration {} ({}) isn't the one pinned in PINNED. If it's merged, put it back as it was and make the change as a new migration numbered one past the last. If it's new in this branch, pin its hash.",
            m.number,
            m.name
        );
    }
    assert_eq!(PINNED.len(), MIGRATIONS.len(), "PINNED has a hash for a migration that isn't in MIGRATIONS");
}

#[test]
fn a_new_store_gets_every_migration() {
    let store = Store::new();
    let mut client = store.client();
    ensure_system_tables(&mut client).unwrap();
    assert_eq!(recorded(&mut client), every_migration());
    // A table and a column from the end of the first migration are there, and the audit log can still only grow.
    assert!(has_column(&mut client, "audit", "through"));
    assert!(has_column(&mut client, "agents", "most_spend_per_month"));
    client.batch_execute(OLD_ROWS).unwrap();
    let edit = client.execute("UPDATE sepia.audit SET outcome = 'changed'", &[]).unwrap_err();
    assert_eq!(edit.as_db_error().map(|e| e.message()), Some("the audit log can only be added to"));
    assert_eq!(client.query_one("SELECT outcome FROM sepia.audit", &[]).unwrap().get::<_, String>(0), "ok");
    // Nor emptied all at once.
    let emptied = client.execute("TRUNCATE sepia.audit", &[]).unwrap_err();
    assert_eq!(emptied.as_db_error().map(|e| e.message()), Some("the audit log can only be added to"));
    assert_eq!(client.query_one("SELECT count(*) FROM sepia.audit", &[]).unwrap().get::<_, i64>(0), 1);
}

#[test]
fn a_store_that_is_up_to_date_is_left_alone() {
    let store = Store::new();
    let mut client = store.client();
    ensure_system_tables(&mut client).unwrap();
    let first: Vec<String> = client.query("SELECT ran_at::text FROM sepia.migrations ORDER BY number", &[]).unwrap().iter().map(|r| r.get(0)).collect();

    // Inside a transaction, as a sync calls it, the check only reads: it takes no advisory lock, and no lock on any
    // table that would make a read wait to write its audit row.
    let mut txn = client.transaction().unwrap();
    ensure_system_tables(&mut txn).unwrap();
    let held: Vec<String> = txn
        .query(
            "SELECT locktype || ' ' || mode || ' ' || COALESCE(relation::regclass::text, '') FROM pg_locks
             WHERE pid = pg_backend_pid() AND (locktype = 'advisory' OR (locktype = 'relation' AND mode <> 'AccessShareLock'))",
            &[],
        )
        .unwrap()
        .iter()
        .map(|r| r.get(0))
        .collect();
    assert_eq!(held, Vec::<String>::new());
    txn.commit().unwrap();

    ensure_system_tables(&mut client).unwrap();
    let again: Vec<String> = client.query("SELECT ran_at::text FROM sepia.migrations ORDER BY number", &[]).unwrap().iter().map(|r| r.get(0)).collect();
    assert_eq!(again, first);
    assert_eq!(recorded(&mut client), every_migration());
}

#[test]
fn a_first_migration_that_fails_leaves_nothing_recorded() {
    let store = Store::new();
    let mut client = store.client();
    let broken_first = Migration {
        number: 1,
        name: "broken_first",
        sql: "CREATE SCHEMA IF NOT EXISTS sepia; CREATE TABLE sepia.one (x integer); ALTER TABLE sepia.nowhere ADD COLUMN z integer;",
    };
    let error = migrate(&mut client, &[broken_first]).unwrap_err().to_string();
    assert!(error.starts_with("Migration 1 (broken_first) failed"), "{error}");
    assert!(error.contains("rolled back"), "{error}");
    let migrations: bool = client.query_one("SELECT to_regclass('sepia.migrations') IS NOT NULL", &[]).unwrap().get(0);
    assert!(!migrations, "the record of migrations is made in the same transaction as the first one, so it rolled back too");
    assert!(!exists(&mut client, "sepia.one"));
}

#[test]
fn processes_starting_at_once_run_each_migration_once() {
    let store = Store::new();
    let n = 8;
    let start = Arc::new(Barrier::new(n));
    let threads: Vec<_> = (0..n)
        .map(|i| {
            let dsn = store.dsn.clone();
            let start = start.clone();
            std::thread::spawn(move || {
                let mut client = Client::connect(&dsn, NoTls).unwrap();
                start.wait();
                // Half start the way a sync does, inside a transaction of their own.
                if i % 2 == 0 {
                    ensure_system_tables(&mut client)
                } else {
                    let mut txn = client.transaction().unwrap();
                    ensure_system_tables(&mut txn)?;
                    txn.commit().map_err(|e| panic!("{e}"))
                }
            })
        })
        .collect();
    for t in threads {
        t.join().unwrap().unwrap();
    }
    assert_eq!(recorded(&mut store.client()), every_migration());
}

const ONE: Migration = Migration { number: 1, name: "one", sql: "CREATE SCHEMA IF NOT EXISTS sepia; CREATE TABLE sepia.one (x integer);" };
const TWO: Migration = Migration { number: 2, name: "two", sql: "CREATE TABLE sepia.two (x integer);" };
const THREE: Migration = Migration { number: 3, name: "three", sql: "ALTER TABLE sepia.one ADD COLUMN y integer;" };
const BROKEN: Migration =
    Migration { number: 2, name: "broken", sql: "CREATE TABLE sepia.two (x integer); ALTER TABLE sepia.nowhere ADD COLUMN z integer;" };
const OTHER: Migration = Migration { number: 2, name: "other", sql: "CREATE TABLE sepia.two (x integer);" };
const INDEX: Migration = Migration { number: 2, name: "index", sql: "CREATE INDEX one_x ON sepia.one (x);" };

fn exists(client: &mut Client, table: &str) -> bool {
    client.query_one("SELECT to_regclass($1) IS NOT NULL", &[&table]).unwrap().get(0)
}

#[test]
fn several_migrations_run_in_order() {
    let store = Store::new();
    let mut client = store.client();
    migrate(&mut client, &[ONE]).unwrap();
    migrate(&mut client, &[ONE, TWO, THREE]).unwrap();
    assert_eq!(recorded(&mut client), [(1, "one".to_string()), (2, "two".to_string()), (3, "three".to_string())]);
    assert!(exists(&mut client, "sepia.two"));
    assert!(has_column(&mut client, "one", "y"));
    let hashes: Vec<String> = client.query("SELECT sha256 FROM sepia.migrations ORDER BY number", &[]).unwrap().iter().map(|r| r.get(0)).collect();
    assert_eq!(hashes, [ONE.sha256(), TWO.sha256(), THREE.sha256()]);
}

#[test]
fn a_failed_migration_keeps_the_ones_before_it() {
    // Both on its own and inside a caller's transaction, which then carries on and commits.
    for inside in [false, true] {
        let store = Store::new();
        let mut client = store.client();
        let error = if inside {
            let mut txn = client.transaction().unwrap();
            let error = migrate(&mut txn, &[ONE, BROKEN]).unwrap_err();
            txn.execute("INSERT INTO sepia.one VALUES (1)", &[]).unwrap();
            txn.commit().unwrap();
            error
        } else {
            migrate(&mut client, &[ONE, BROKEN]).unwrap_err()
        };
        // A missing table is named only by its code, because a cast of stored text to a table name gives the same error.
        assert!(error.message().starts_with("Migration 2 (broken) failed: an error (SQLSTATE 42P01)"), "{error}");
        assert!(error.message().contains("as it was before it"), "{error}");
        assert!(!error.fix().is_empty());
        assert_eq!(recorded(&mut client), [(1, "one".to_string())], "inside a transaction: {inside}");
        assert!(!exists(&mut client, "sepia.two"));
        // Fixed, it runs next time.
        migrate(&mut client, &[ONE, TWO]).unwrap();
        assert_eq!(recorded(&mut client), [(1, "one".to_string()), (2, "two".to_string())]);
    }
}

#[test]
fn a_store_that_ran_another_migration_under_the_same_number_stops() {
    let store = Store::new();
    let mut client = store.client();
    migrate(&mut client, &[ONE, TWO]).unwrap();
    // Found before anything runs, whether or not there's something new to run.
    for migrations in [&[ONE, OTHER][..], &[ONE, OTHER, THREE][..]] {
        let error = migrate(&mut client, migrations).unwrap_err();
        assert_eq!(error.message(), "The store ran `two` as migration 2, but this version of Sepia's migration 2 is `other`.");
        assert!(error.fix().contains("Renumber"));
    }
    assert!(!has_column(&mut client, "one", "y"), "nothing after the mismatch ran");
}

#[test]
fn a_migration_edited_after_it_ran_stops() {
    let store = Store::new();
    let mut client = store.client();
    migrate(&mut client, &[ONE, TWO]).unwrap();
    let edited = Migration { number: 2, name: "two", sql: "CREATE TABLE sepia.two (x integer, y integer);" };
    let error = migrate(&mut client, &[ONE, edited]).unwrap_err();
    assert_eq!(error.message(), "Migration 2 (two) has changed since this store ran it.");
    // An older one, edited, is found before anything runs, with or without something new to run.
    let edited = Migration { number: 1, name: "one", sql: "CREATE TABLE sepia.one (x bigint);" };
    for migrations in [&[edited, TWO][..], &[Migration { number: 1, name: "one", sql: "CREATE TABLE sepia.one (x bigint);" }, TWO, THREE][..]] {
        let error = migrate(&mut client, migrations).unwrap_err();
        assert_eq!(error.message(), "Migration 1 (one) has changed since this store ran it.");
        assert!(error.fix().contains("drop its database"), "{error}");
    }
    assert!(!has_column(&mut client, "one", "y"));
}

#[test]
fn a_store_ahead_of_this_version_stops() {
    let store = Store::new();
    let mut client = store.client();
    migrate(&mut client, &[ONE, TWO]).unwrap();
    let error = migrate(&mut client, &[ONE]).unwrap_err();
    assert_eq!(error.message(), "The store has run migration 2 (two), which this version of Sepia doesn't have.");
}

#[test]
fn a_migration_waits_only_so_long_for_a_table_in_use_and_has_no_time_limit_of_its_own() {
    let store = Store::new();
    let mut client = store.client();
    migrate(&mut client, &[ONE]).unwrap();
    // Another connection is writing to the table, the way a sync would, and the migration needs a lock on it.
    let mut sync = store.client();
    let mut writing = sync.transaction().unwrap();
    writing.execute("INSERT INTO sepia.one VALUES (1)", &[]).unwrap();
    // A statement_timeout the login sets, here shorter than the lock wait, doesn't cut the migration short.
    client.batch_execute("SET statement_timeout = '1s';").unwrap();
    let started = std::time::Instant::now();
    let error = migrate(&mut client, &[ONE, INDEX]).unwrap_err();
    let waited = started.elapsed().as_secs();
    assert!(waited + 1 >= LOCK_WAIT_SECONDS as u64 && waited < LOCK_WAIT_SECONDS as u64 + 10, "waited {waited}s");
    assert!(error.message().starts_with("Migration 2 (index) waited more than"), "{error}");
    assert!(error.fix().starts_with("Stop syncs"), "{error}");
    writing.commit().unwrap();
    assert_eq!(recorded(&mut client), [(1, "one".to_string())]);
    let limit: String = client.query_one("SELECT current_setting('statement_timeout')", &[]).unwrap().get(0);
    assert_eq!(limit, "1s");
    // With the table free, it runs.
    migrate(&mut client, &[ONE, INDEX]).unwrap();
    assert_eq!(recorded(&mut client).len(), 2);
}

#[test]
fn inside_a_transaction_the_time_limits_are_put_back() {
    let store = Store::new();
    let mut client = store.client();
    let mut txn = client.transaction().unwrap();
    txn.batch_execute("SET LOCAL statement_timeout = '30s'; SET LOCAL lock_timeout = '2s'; SET LOCAL transaction_timeout = '1min';").unwrap();
    migrate(&mut txn, &[ONE, TWO]).unwrap();
    let row = txn.query_one("SELECT current_setting('statement_timeout'), current_setting('lock_timeout'), current_setting('transaction_timeout')", &[]).unwrap();
    assert_eq!(
        (row.get::<_, String>(0), row.get::<_, String>(1), row.get::<_, String>(2)),
        ("30s".to_string(), "2s".to_string(), "1min".to_string())
    );
    txn.commit().unwrap();
    assert_eq!(recorded(&mut client).len(), 2);
}

#[test]
fn an_error_that_can_quote_a_value_gives_only_its_code() {
    let store = Store::new();
    let mut client = store.client();
    let raises = Migration { number: 1, name: "raises", sql: "DO $$ BEGIN RAISE EXCEPTION 'the stored value is %', 'Acme Ltd'; END $$;" };
    let error = migrate(&mut client, &[raises]).unwrap_err();
    assert_eq!(error.message(), "Migration 1 (raises) failed: an error (SQLSTATE P0001). It was rolled back, so the store is as it was before it.");
}

#[test]
fn inside_a_transaction_that_isnt_read_committed_it_stops() {
    let store = Store::new();
    let mut client = store.client();
    let mut txn = client.build_transaction().isolation_level(postgres::IsolationLevel::RepeatableRead).start().unwrap();
    let error = migrate(&mut txn, &[ONE]).unwrap_err();
    assert!(error.message().starts_with("Can't upgrade the store inside a transaction that isn't read committed"), "{error}");
    assert!(error.fix().starts_with("Upgrade the store on a connection of its own first"), "{error}");
    // The caller's transaction carries on.
    txn.query_one("SELECT 1", &[]).unwrap();
    txn.commit().unwrap();
    assert!(!exists(&mut client, "sepia.one"));
}

#[test]
fn processes_starting_at_once_under_repeatable_read_run_each_migration_once() {
    // A login whose transactions are repeatable read by default still has its migrations read committed.
    let store = Store::new();
    let n = 8;
    let start = Arc::new(Barrier::new(n));
    let threads: Vec<_> = (0..n)
        .map(|_| {
            let dsn = store.dsn.clone();
            let start = start.clone();
            std::thread::spawn(move || {
                let mut client = Client::connect(&dsn, NoTls).unwrap();
                client.batch_execute("SET default_transaction_isolation = 'repeatable read';").unwrap();
                start.wait();
                ensure_system_tables(&mut client)
            })
        })
        .collect();
    for t in threads {
        t.join().unwrap().unwrap();
    }
    assert_eq!(recorded(&mut store.client()), every_migration());
}

#[test]
fn a_second_process_waits_out_the_first_whatever_its_login_sets() {
    // A login with a short lock_timeout of its own still waits for another process's migration to finish.
    let store = Store::new();
    let mut first = store.client();
    first.execute("SELECT pg_advisory_lock($1)", &[&MIGRATION_LOCK]).unwrap();
    // The first holds the lock for five times the second's own lock_timeout, and says so just before it lets go. A
    // clock can't tell: on a busy machine the second may take most of that time to connect.
    let letting_go = Arc::new(AtomicBool::new(false));
    let says = letting_go.clone();
    let release = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(1000));
        says.store(true, Ordering::SeqCst);
        first.execute("SELECT pg_advisory_unlock($1)", &[&MIGRATION_LOCK]).unwrap();
    });
    let mut client = store.client();
    client.batch_execute("SET lock_timeout = '200ms';").unwrap();
    migrate(&mut client, &[ONE]).unwrap();
    assert!(letting_go.load(Ordering::SeqCst), "it didn't wait for the first process");
    release.join().unwrap();
    assert_eq!(recorded(&mut client), [(1, "one".to_string())]);
}

#[test]
fn a_store_that_refuses_the_login_says_so() {
    let error = sepia_engine::connect_store(&store::dsn("postgres").replace("password=sepia-dev", "password=wrong")).err().unwrap().to_string();
    assert!(error.contains("password authentication failed"), "{error}");
    assert!(error.contains("SEPIA_STORE") && !error.contains("wrong"), "{error}");
}

/// A store as Sepia v0.1.0 made it, with the 67 migrations it ran.
const V0_1_0: &str = include_str!("stores/v0.1.0.sql");
/// Rows for every table the baseline replaced, written before the upgrade.
const OLD_ROWS_OF_EACH: &str = include_str!("stores/old_rows.sql");

/// Everything that makes up the store's tables: columns, constraints, indexes, triggers and sequences.
fn shape(client: &mut Client) -> Vec<String> {
    client
        .query(
            "SELECT format('%s.%s %s %s %s %s', table_name, column_name, udt_name, is_nullable, column_default, is_identity) AS s
               FROM information_schema.columns WHERE table_schema = 'sepia'
             UNION ALL SELECT format('%s %s %s', conrelid::regclass, conname, pg_get_constraintdef(oid)) FROM pg_constraint WHERE connamespace = 'sepia'::regnamespace
             UNION ALL SELECT indexdef FROM pg_indexes WHERE schemaname = 'sepia'
             UNION ALL SELECT pg_get_triggerdef(t.oid) FROM pg_trigger t JOIN pg_class c ON c.oid = t.tgrelid WHERE c.relnamespace = 'sepia'::regnamespace AND NOT tgisinternal
             UNION ALL SELECT 'sequence ' || relname FROM pg_class WHERE relnamespace = 'sepia'::regnamespace AND relkind = 'S'
             ORDER BY 1",
            &[],
        )
        .unwrap()
        .iter()
        .map(|r| r.get(0))
        .collect()
}

/// Runs the migrations between v0.1.0 and the baseline as the version before did, and records them.
fn run_the_rest(client: &mut Client) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../schema/upgrade");
    let mut files: Vec<_> = std::fs::read_dir(dir).unwrap().map(|f| f.unwrap().path()).filter(|p| !p.ends_with("to_baseline.sql")).collect();
    files.sort();
    assert_eq!(files.len(), 11);
    for (i, file) in files.iter().enumerate() {
        let sql: &'static str = Box::leak(std::fs::read_to_string(file).unwrap().into_boxed_str());
        let name = file.file_stem().unwrap().to_str().unwrap().split_once('_').unwrap().1;
        client.batch_execute(sql).unwrap();
        let sha = Migration { number: 0, name: "", sql }.sha256();
        client.execute("INSERT INTO sepia.migrations (number, name, sha256) VALUES ($1, $2, $3)", &[&(68 + i as i32), &name, &sha]).unwrap();
    }
}

#[test]
fn a_v0_1_0_store_becomes_the_same_as_a_new_one() {
    let (old, new) = (Store::new(), Store::new());
    let (mut upgraded, mut fresh) = (old.client(), new.client());
    upgraded.batch_execute(V0_1_0).unwrap();
    ensure_system_tables(&mut upgraded).unwrap_or_else(|e| panic!("{}", e.message()));
    ensure_system_tables(&mut fresh).unwrap();
    assert_eq!(recorded(&mut upgraded), every_migration());
    let (is, should) = (shape(&mut upgraded), shape(&mut fresh));
    assert_eq!(is.iter().filter(|l| !should.contains(l)).collect::<Vec<_>>(), Vec::<&String>::new(), "only in the upgraded one");
    assert_eq!(should.iter().filter(|l| !is.contains(l)).collect::<Vec<_>>(), Vec::<&String>::new(), "only in the new one");
    ensure_system_tables(&mut upgraded).unwrap();
}

#[test]
fn a_store_from_before_the_baseline_keeps_its_rows() {
    use sepia_core::audit;
    let store = Store::new();
    let mut client = store.client();
    client.batch_execute(V0_1_0).unwrap();
    run_the_rest(&mut client);
    client.batch_execute(OLD_ROWS_OF_EACH).unwrap();
    // Two entries of the audit log, chained the old way.
    let entry = audit::Entry { actor_id: "ana", level: 1, model_version: "v1", tool: "get_object", outcome: "ok", ..Default::default() };
    let mut prev = "0".repeat(64);
    for id in 1..=2i64 {
        let hash = audit::chained_hash(id, 1_000_000 * id, &entry, &prev);
        client
            .execute(
                "INSERT INTO sepia.audit (id, at, actor_id, level, compartments, model_version, tool, args, outcome, records, withheld, millis, prev_hash, entry_hash)
                 VALUES ($1::bigint, to_timestamp($1::bigint), 'ana', 1, '{}', 'v1', 'get_object', $4, 'ok', '{}', '{}', 0, $2, $3)",
                &[&id, &prev, &hash, &entry.args],
            )
            .unwrap();
        prev = hash;
    }
    client.execute("INSERT INTO sepia.audit_chain (one, last_id, last_hash) VALUES (true, 2, $1)", &[&prev]).unwrap();
    client.batch_execute("INSERT INTO sepia.audit_sink (one, sent_id) VALUES (true, 1)").unwrap();

    ensure_system_tables(&mut client).unwrap_or_else(|e| panic!("{}", e.message()));

    // Each query gives the row back from where it's kept now.
    for (what, sql) in [
        ("mail address", "SELECT mail_address = 'Ana@firm.example' AND mail_digest AND prefs->'mail'->>'set_by' = 'ben' FROM sepia.actors WHERE id = 'ana'"),
        ("choices", "SELECT prefs->>'language' = 'de' AND prefs->>'chat_carrier' = 'slack' AND prefs->'pings'->'mention'->>'place' = 'email' AND prefs->'mail_image_senders' ? 'shop@x.example' FROM sepia.actors WHERE id = 'ana'"),
        ("last visit", "SELECT (prefs->'visit'->>'previous')::timestamptz = '2026-12-01' FROM sepia.actors WHERE id = 'ana'"),
        ("known types", "SELECT (prefs->'known_types'->'Invoice'->>'uses')::int = 3 FROM sepia.actors WHERE id = 'chaser'"),
        ("prices", "SELECT input_per_million = 2 AND output_per_million = 8 AND tier_jobs = '{draft,summary}' FROM sepia.ai_endpoints"),
        ("read marks", "SELECT array_agg(cursor ORDER BY entity) = '{9,42}' FROM sepia.sync_cursors WHERE source = 'erp'"),
        ("inbox", "SELECT validity = 7 AND last_uid = 120 FROM sepia.sync_cursors WHERE source = 'post' AND entity = '_mail_inbox'"),
        ("messages", "SELECT array_agg(kind ORDER BY id) = '{thread,reply,notice}' FROM sepia.messages"),
        ("a reply's file", "SELECT r.body = 'On its way' AND d.bytes = '\\x0102' FROM sepia.documents d JOIN sepia.messages r ON r.id = d.reply_id AND r.kind = 'reply'"),
        ("passages", "SELECT array_agg(about ORDER BY about) = '{Contract 9,Order 7}' FROM sepia.passages WHERE words @@ to_tsquery('simple', 'pay | where')"),
        ("chat links", "SELECT array_agg(provider || ' ' || person || ' ' || external_user ORDER BY provider, person, external_user) = '{discord ana D1,slack ana U1,slack ana U2,slack ben U1,teams ana A1}' FROM sepia.channel_links"),
        ("a link asked for", "SELECT NOT confirmed FROM sepia.channel_links WHERE external_user = 'U2'"),
        ("chat messages", "SELECT array_agg(external_id ORDER BY external_id) = '{17.1,act1,m1}' FROM sepia.channel_messages WHERE key = 'question-1'"),
        ("chat edits", "SELECT count(*) = 2 FROM sepia.channel_messages WHERE replaces = 'question-0'"),
        ("agent work", "SELECT w.kind = 'agent_run' AND w.owner = 'chaser' AND i.title = 'Late' FROM sepia.sessions s JOIN sepia.work_items w ON w.id = s.work_id JOIN sepia.work_items i ON i.id = w.item_id AND i.kind = 'item'"),
        ("jobs", "SELECT array_agg(kind || ' ' || state ORDER BY kind) = '{file_read failed,filing filed,scan waiting}' FROM sepia.jobs"),
        ("evals", "SELECT array_agg(r.kind || ' ' || e.total ORDER BY r.kind) = '{agent 3,copilot 1}' FROM sepia.eval_results r JOIN sepia.eval_runs e ON e.id = r.run_id AND e.kind = r.kind AND r.passed"),
        ("widgets", "SELECT array_agg(result ORDER BY day NULLS FIRST) = ARRAY['1', '5']::jsonb[] FROM sepia.widget_cache"),
        ("backups", "SELECT value->>'recipient' = 'age1x' AND value->>'keep_daily' = '9' AND value->>'hour' = '4' AND (value->>'started')::bool FROM sepia.settings WHERE key = 'backups'"),
        ("sent audit", "SELECT sent_seq = 1 FROM sepia.audit_sink"),
    ] {
        assert_eq!(client.query_one(sql, &[]).unwrap_or_else(|e| panic!("{what}: {e:?}")).get::<_, Option<bool>>(0), Some(true), "{what}");
    }

    let before = audit::verify(&mut client).unwrap();
    assert!(before.holds() && before.unsealed == 2, "{:?}", before.breaks);
    assert_eq!(audit::seal_pending(&mut client).unwrap(), 2);
    assert!(audit::verify(&mut client).unwrap().holds());
    // The next rows get ids of their own.
    client.batch_execute("INSERT INTO sepia.work_items (object, level, compartments) VALUES ('Invoice/2', 1, '{}'); INSERT INTO sepia.messages (system, message_key) VALUES ('post', '<2@x>')").unwrap();
}

#[test]
fn a_store_from_before_v0_1_0_says_what_to_start_first() {
    let store = Store::new();
    let mut client = store.client();
    client.batch_execute(V0_1_0).unwrap();
    client.batch_execute("DELETE FROM sepia.migrations WHERE number > 60").unwrap();
    let error = ensure_system_tables(&mut client).unwrap_err();
    assert_eq!((error.message(), error.fix()), ("This store is from before Sepia v0.1.0: the last migration it ran is 60.", "Start Sepia v0.1.0 on it once, then this version again."));
    assert!(exists(&mut client, "agent_work"));
}
