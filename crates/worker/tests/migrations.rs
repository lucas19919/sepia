//! The store's numbered migrations: a new store gets them all, a store made before they were counted upgrades and
//! keeps its rows, a store that's up to date is left alone, and two processes starting at once don't collide. Needs
//! the store from `docker compose up` in `deploy/`.

use crate::store;
use postgres::{Client, NoTls};
use sepia_schema::{LOCK_WAIT_SECONDS, MIGRATIONS, MIGRATION_LOCK, Migration, ensure_system_tables, migrate};
use std::collections::BTreeMap;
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

/// How many rows each system table holds, leaving out the record of migrations.
fn row_counts(client: &mut Client) -> BTreeMap<String, i64> {
    let tables: Vec<String> = client
        .query("SELECT table_name::text FROM information_schema.tables WHERE table_schema = 'sepia' AND table_type = 'BASE TABLE' AND table_name <> 'migrations'", &[])
        .unwrap()
        .iter()
        .map(|r| r.get(0))
        .collect();
    tables.into_iter().map(|t| {
        let n: i64 = client.query_one(&format!("SELECT count(*) FROM sepia.\"{t}\""), &[]).unwrap().get(0);
        (t, n)
    }).collect()
}

/// The check that decided whether the old script ran: a store with these six tables counted as up to date.
fn old_marker_check(client: &mut Client) -> bool {
    client
        .query_one("SELECT to_regclass('sepia.widget_cache') IS NOT NULL AND to_regclass('sepia.agent_notes') IS NOT NULL AND to_regclass('sepia.work_routing') IS NOT NULL AND to_regclass('sepia.endpoint_prices') IS NOT NULL AND to_regclass('sepia.slack_messages') IS NOT NULL AND to_regclass('sepia.source_syncs') IS NOT NULL", &[])
        .unwrap()
        .get(0)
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
    (1, "db0cd52ed76fd7ed13b15c63fd3f3d55eea8d719f9f06dc23e3f1e829f0deaf5"),
    (2, "19a0f2f4623cfb350c5e55f42d95b26452273921c454fcf941e2f91b59742052"),
    (3, "edbe5a37553b02bdf69df22bc5a5406362bedba1a5900f10dbf2480a41817e05"),
    (4, "b86462faba8bc73c360b044f3a1de0ece690ed630126df2194ee855be9b125e6"),
    (5, "e7662e9aa2734a1967832969353354dddee7017fe0f48d9d30c97a526af559a7"),
    (6, "fe74be49aae9775de5531eb87fce0b38d45532c0dd4525c073a5ad8f3033b3fe"),
    (7, "7e8b229b863d731cb048b695d6b5517580ec9094bc4d6c2ba395b5086f6bb742"),
    (8, "34c462864c1956ecb2e229d3b709a0fe81a74ae17a20c16e63cf2f8877eebb5b"),
    (9, "16d697efb0badff7eb388907d735e80b48fa10f75b5620c5ecadcf83a727a8f6"),
    (10, "629a5e627473af2a9184f99907f8a33dc942067e2642899f9d0fd995e99032e3"),
    (11, "4d28cfef6262f32ff51a41eec46b2ba16e57d31a822caf35b5e163ef84b4e807"),
    (12, "c74b8e1a772460af32a370a37516c62015c2c0380dec5fd247489907ff7899dd"),
    (13, "78cd44e515101cf695e584fe96eceb0ee65143fbd737c99649decee41998b4d2"),
    (14, "3f427a52504a2ab1aac7dd226f238b784b30769af704de6254b7c99557cb29c0"),
    (15, "9f510937c38712d92e7ffe52859943be06449663232a68cc114d75ac7757cd8c"),
    (16, "1f815f203dd30a5daf36f05f3feb9a557cc1ba3c478d7246c9a83d4c92692796"),
    (17, "225fffa343ac66f74e64695e1b1aa8114a8b1309ca313dccf4d340a87eeba216"),
    (18, "778fa484f2c6057d06d3dc8ef2817ba32f14569f66a5065123e5cd00f95d114f"),
    (19, "2f90ba0ebbbe16545946c73eb85345300f4da04dceeeb89bb91870dcd4787303"),
    (20, "2e8431c02babbc4c1360af1bec84aee916636bef073d50f50ed942d67f7e834d"),
    (21, "68d5c0504571071594be1fa892478a932d70798b9ed277f1f5f7fa821fdfeb0c"),
    (22, "bc491b993e98c247291c80551fade741682039352ef6ef338ec8ff3c90233f5f"),
    (23, "b89c60386964f348fe68b2f3e5794bb3d7fc78355867c94297c78ad267a9850e"),
    (24, "3204837f93a92496a505dfbbea80a744f37cefc7ad7c3465893ba89cb4e4e9c5"),
    (25, "c5a8a897d484ee152f6904d3275a01b2c236e02c6ac130554941423861cd634d"),
    (26, "83a70261c157cf6b947d8558f428afd9a7f2b37b0d2d10770d9f5e8f238c7205"),
    (27, "054b721f25b0fa9e13749f155677a29e7b22cc527b74b70b9ae08833d0d4b58d"),
    (28, "ba57cb340d4d3f6cd62cee017d870fd50b033f9d88f2c1ad647889c9ff6c5cfd"),
    (29, "7019212c123375bba4a866dd974d88a252e01b4cf7ffba63a4a550bcf172c290"),
    (30, "010af89629a792e0470d6d50a3833d3b8b671f834407d9b9b73bdeead386611e"),
    (31, "2cc3bff3c592e5d7312607c5fb7143c72bb0068a24018be3e93997c69ed7a3ae"),
    (32, "67977b3a8f57f5d5b6a7061c8423385c3881a0aaf3dd69724ab94a6c40fd75b5"),
    (33, "db62cc2ea8bbfad6d6862a667b4ae391f036b2784a5f77be0c4621eba5be2f83"),
    (34, "11c4aea83d090b7a5513b7b4a1d990fe890e93c84444596c0c99f73a3046514e"),
    (35, "8c791ecfdd178ec1d7d08700bae50c5043a751228d655adde1e1d6ccb7dcfc38"),
    (36, "d7b6846ee71b2a4c89c7e6a3559da79dbb54339c082b1db34add7cc75b783224"),
    (37, "dc2080151bb2cd620cb91cc18b0b29988b5554cb0698549c4df721955ae33c18"),
    (38, "f88ab9eed6506a0b390ecfff9a1d8ca4fc76b027c4b64d7663d205116ffa8561"),
    (39, "b98d38dd61cbde11258b9e559be810d08a6c7620e1d65b91a31fb254bdb5bb69"),
    (40, "5f3dda28d1dbc787eb5965af7df83d3c4bdee60ec6e612de89e23f5040d7cec9"),
    (41, "f30cfe8cd199787388c4b142fec2c5654d03f144f1821020c8ca101bb98c2aae"),
    (42, "89e99d15f4f9e14a9d1c57be0ea69e12145ee43fde6199e195532f5669c433df"),
    (43, "7da4942e39dd41304fb18a942f36fcb2bbf1fa39ee0148708e643dd2a0849ee0"),
    (44, "9fdcb41bc5a5afe98cebc4778f7ae90268e6abf076d4534b8194394780e3257e"),
    (45, "e81b15d23ad7261ecc7612813fc054e17233688e8117eb616b222c94ed8eaac5"),
    (46, "77404568bb9e5e8583c3217d7fedc3e812ff3cadd9d4eda3b3f6af279bb384ef"),
    (47, "60f9f59978b716921706064226684666a7052358172c8f6a853a165cf9d6b5d4"),
    (48, "5ffcf389a32379ab9749f687fd53558f2362cbc1ba8e0de4c5fa8733abebc5a9"),
    (49, "01b8dd4a6a8c1e8ae4fbb0fce4ab26f848619e217ea9444597796850bc90f331"),
    (50, "caf42872627cbd842b6821585d250941e31ee94fc216bbe13a312a59d981c675"),
    (51, "95a8e82d3bf01f7d576ffe830af5c046488d11035154ade0898d3757da32812c"),
    (52, "f4222ebda4dd726bde36f5a6b03aac018a7801626d19115ae5764a7e5eca40e1"),
    (53, "fb1676ae47d4538f45e5586b40b1b78995641ab89890adf347ca5fe001616cf3"),
    (54, "3d862d02022ce2d7cc4c56641bdaa7647d37b090b01e26189c004bb854f4a9f0"),
    (55, "af833d392aa07e9acbe230897b0e1b5c59d503b1c1cfebaf840a74dc8d468fb6"),
    (56, "99d78d787a37b24d72af0e6ae2141af40df029cf690d65c2cdd5829722e08bbc"),
    (57, "523abb4c57d6d2118950800f581ed1040d5ab4edde5de00d99683e3480195e1d"),
    (58, "424baff0d283ca3444809123b475fe18cab5c9cf57cf21aef0587b6c41eb6f9c"),
    (59, "7cf31b82c639ae4aba532dd60d988aa72e005e4086e7ec25f733acfce1cf2263"),
    (60, "583e529b82b1f16b653afc0f3843be5631e23fa4a45f99cdc77d128a48bfbb4b"),
    (61, "697d94ef1f71a2e51b473ad109ee57c7a550ffe74cc36d699ac6878fda0d0a9d"),
    (62, "9c55c253bb88f8c7c8d078827f9103fb825620acf5c40c643a5dc00cea7e5bc6"),
    (63, "e9f9b08bea6ce6cadaec65e7b9f20ede3a1f758d3b9ec12bc2660f7813aafab9"),
    (64, "a45c6a194d513ebe9234c593dc6ad9c0d7dfce4d3b7236fcb1b3df18e23ae2c8"),
    (65, "25a8e9d5e22e7da88603faf54f7d170048bc30bc8fe25b98d0447bcbf1e6a652"),
    (66, "44cad2c47d8e47d0dbb3239ebd3e5dcad35ec43618d608208444847451e5481d"),
    (67, "f54abe55c0053fa632aab5d86503321112e31ef0554e92e7c882d1ae45ff1b58"),
    (68, "cef7e3883bd0cdd69629801c07ada777304606d38a64a1e83811f1a25346c6b6"),
    (69, "93e4f52c2cb95f8e703f4bcbfee904296cf74d41a6c21fb58d7ce111e1332022"),
    (70, "b0860d8f6bfffe845e79317b3b114f2e92fa29a863526ea0901816eecedff96a"),
    (71, "baa34ee74b21ea3732df2d9d66f49fe2edbce936058d45edfd06f9d3e41ebba9"),
    (72, "97ddc9bc986860ce13507b8b47ea543f300641862ee7eeae3aa2f7fc99392233"),
    (73, "db1aaf18bbe05d11c5c0a51746cbf770e98e728f9da0ec915a8bc9189284decf"),
    (74, "844b4cff276552675f9b33b865a6f2ae0f084a906b63d1b5324ddebf75c0af20"),
    (75, "f7fc1b97c648623011b1627303929bd23ff6e689ca81ccca921e90664f2c0992"),
    (76, "ea078efd13b6c1b0d0f6aa6e0da5c6d4eab1346d24445db27140d289733ac618"),
    (77, "e3231fd6c6a49860f6ff21edba62abcfe08f0ba34e21b42e47baf0a5f950bfc6"),
    (78, "bf7510e348f681a092e0e2ec2ea314ef83ba77315f49fdd7393ecefffc3ea68e"),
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
/// 31 stops TRUNCATE on the audit log, which nothing in Sepia runs.
const REVIEWED_TRIGGERS: &[(i32, &str)] = &[(31, "AUDIT_NEVER_TRUNCATED")];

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
fn only_the_reviewed_trigger_is_let_through() {
    let found = breaks_the_previous_version(MIGRATIONS[30].sql);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(reviewed_trigger(31, &found[0]));
    assert!(!reviewed_trigger(32, &found[0]), "it's let through for its own migration only");
    let other = breaks_the_previous_version("CREATE OR REPLACE TRIGGER audit_never_truncated BEFORE INSERT ON sepia.audit FOR EACH ROW EXECUTE FUNCTION f();");
    assert!(!reviewed_trigger(31, &other[0]), "nor for any other kind of trigger");
}

#[test]
fn a_store_from_before_migrations_upgrades_and_keeps_its_rows() {
    // A store made by the old script, then given rows, from a version before `sepia.audit.through` existed. Its six
    // marker tables are all there, so the old check called it up to date and the column never arrived.
    let store = Store::new();
    let mut client = store.client();
    let mut txn = client.transaction().unwrap();
    txn.batch_execute(MIGRATIONS[0].sql).unwrap();
    txn.batch_execute("ALTER TABLE sepia.audit DROP COLUMN through;").unwrap();
    txn.batch_execute(OLD_ROWS).unwrap();
    txn.commit().unwrap();
    assert!(old_marker_check(&mut client));
    assert!(!has_column(&mut client, "audit", "through"));
    let before = row_counts(&mut client);

    ensure_system_tables(&mut client).unwrap();

    assert!(has_column(&mut client, "audit", "through"));
    assert_eq!(recorded(&mut client), every_migration());
    // Every table it had keeps its rows. Later migrations add tables of their own, which start empty.
    let after = row_counts(&mut client);
    for (table, n) in &before {
        assert_eq!(after.get(table), Some(n), "{table} lost rows");
    }
    assert!(after.iter().filter(|(t, _)| !before.contains_key(*t)).all(|(_, n)| *n == 0), "a new table starts empty: {after:?}");
    let names: Vec<String> = client.query("SELECT new_value::text FROM sepia.history ORDER BY id", &[]).unwrap().iter().map(|r| r.get(0)).collect();
    assert_eq!(names, ["\"Acme\"", "5"]);
}

#[test]
fn a_store_from_an_early_version_upgrades_and_keeps_its_rows() {
    // The script as it stood before history could come from actions: `sync_id` was required, and there was no `run_id`,
    // no runs, no flags and none of the tables after them.
    let store = Store::new();
    let mut client = store.client();
    let cut = MIGRATIONS[0].sql.find("ALTER TABLE sepia.history ALTER COLUMN sync_id DROP NOT NULL").unwrap();
    client.batch_execute(&MIGRATIONS[0].sql[..cut]).unwrap();
    client.batch_execute(OLD_ROWS).unwrap();
    assert!(!old_marker_check(&mut client));
    assert!(!has_column(&mut client, "history", "run_id"));
    let before = row_counts(&mut client);

    ensure_system_tables(&mut client).unwrap();

    assert!(has_column(&mut client, "history", "run_id"));
    assert!(has_column(&mut client, "actors", "external_id"));
    assert_eq!(recorded(&mut client), every_migration());
    let after = row_counts(&mut client);
    for (table, n) in &before {
        assert_eq!(after.get(table), Some(n), "{table} lost rows");
    }
    assert_eq!(after.get("runs"), Some(&0));
}

/// An app installed before Sepia kept what each was installed from: its files are still in `sepia.packs`, so it can be
/// updated too. One the workspace saved again after installing it may not be what was installed, so it's left out.
#[test]
fn the_apps_installed_already_keep_the_files_they_were_installed_from() {
    let store = Store::new();
    let mut client = store.client();
    let at = MIGRATIONS.iter().position(|m| m.name == "app_files").unwrap();
    migrate(&mut client, &MIGRATIONS[..at]).unwrap();
    client
        .batch_execute(
            r#"INSERT INTO sepia.packs (id, origin, files, updated_at) VALUES
                 ('crm', 'builtin', '{"app.yaml": "name: CRM"}', now()),
                 ('visits', 'workspace', '{"app.yaml": "name: Visits"}', now() - interval '2 days'),
                 ('tickets', 'workspace', '{"app.yaml": "name: Tickets, saved again"}', now()),
                 ('unused', 'builtin', '{}', now());
               INSERT INTO sepia.model_releases (number, version, kind, published_at, ontology, bindings, review) VALUES
                 (1, 'v1', 'new', now() - interval '3 days', '', '', '{}'),
                 (2, 'v2', 'app', now() - interval '1 day', '', '', '{"apps": [{"app": "crm", "change": "app_1"}]}'),
                 (3, 'v3', 'app', now() - interval '1 day', '', '', '{"apps": [{"app": "crm", "change": "app_1"}, {"app": "visits", "change": "app_2"}, {"app": "tickets", "change": "app_3"}]}');"#,
        )
        .unwrap();
    ensure_system_tables(&mut client).unwrap();
    let kept: Vec<(String, String, String)> =
        client.query("SELECT change, app, files->>'app.yaml' FROM sepia.app_files ORDER BY change", &[]).unwrap().iter().map(|r| (r.get(0), r.get(1), r.get(2))).collect();
    let s = |a: &str, b: &str, c: &str| (a.to_string(), b.to_string(), c.to_string());
    assert_eq!(kept, [s("app_1", "crm", "name: CRM"), s("app_2", "visits", "name: Visits")]);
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
fn a_migration_that_fails_leaves_nothing_recorded() {
    // A store holding a widget of a kind the first migration's check doesn't allow can't take that migration, and
    // the failure leaves the store as it was rather than half-migrated.
    let store = Store::new();
    let mut client = store.client();
    client.batch_execute(MIGRATIONS[0].sql).unwrap();
    client.batch_execute(OLD_ROWS).unwrap();
    client
        .batch_execute(
            "ALTER TABLE sepia.widgets DROP CONSTRAINT widgets_kind_check;
             INSERT INTO sepia.dashboards (owner, title) VALUES ('ana', 'Home');
             INSERT INTO sepia.widgets (dashboard_id, position, title, kind, source) VALUES (1, 0, 'Odd', 'not a kind', '{}');",
        )
        .unwrap();
    let error = ensure_system_tables(&mut client).unwrap_err().to_string();
    assert!(error.starts_with("Migration 1 (system_tables) failed"), "{error}");
    assert!(error.contains("constraint widgets_kind_check") && error.contains("rolled back"), "{error}");
    assert!(!error.contains("not a kind"), "the error quotes a stored value: {error}");
    let migrations: bool = client.query_one("SELECT to_regclass('sepia.migrations') IS NOT NULL", &[]).unwrap().get(0);
    assert!(!migrations, "the record of migrations is made in the same transaction as the first one, so it rolled back too");
    let check: i64 = client.query_one("SELECT count(*) FROM pg_constraint WHERE conname = 'widgets_kind_check'", &[]).unwrap().get(0);
    assert_eq!(check, 0);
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
fn a_store_whose_record_was_emptied_runs_the_first_migration_again_and_keeps_its_rows() {
    // As after `TRUNCATE sepia.migrations`, or restoring a store's tables without their rows.
    let store = Store::new();
    let mut client = store.client();
    ensure_system_tables(&mut client).unwrap();
    client.batch_execute(OLD_ROWS).unwrap();
    client.batch_execute("TRUNCATE sepia.migrations;").unwrap();
    let before = row_counts(&mut client);
    ensure_system_tables(&mut client).unwrap();
    assert_eq!(recorded(&mut client), every_migration());
    assert_eq!(row_counts(&mut client), before);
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
