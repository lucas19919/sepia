//! What Sepia keeps about a person besides their records, for an erasure (`erasure.rs`).
//!
//! - **What's about their records goes:** the runs on them and what those sent, signals, tasks, questions, links for
//!   people outside, quarantined rows, and any conversation with a model that read one of them.
//! - **Anywhere else, their name and address are taken out,** and the rest stays. A name counts, theirs or another the
//!   firm gave them, only if it has more than one word and no other record of its type is called the same.
//! - **Their email threads** lose their messages, and so does what they sent in somebody else's. A message's key stays,
//!   so it isn't read in again. The worker cuts what's left of a message into passages again, for search.
//! - **Training data frozen from their conversations,** or that names them, is emptied, and can't be trained on.
//!
//! What a frozen record holds, the audit log and backups are never changed here.

use crate::engine::{Engine, Refusal};
use crate::erasure::Address;
use sepia_schema::{ident, table};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

/// How many names one search of what's written looks for at a time.
const AT_ONCE: usize = 200;
/// The fewest letters and digits a name has to be looked for in what's written.
const SHORTEST: usize = 5;

/// What's cleared because it's about a record erased: a table, which of its rows, and what's set. `g.objects` is each
/// record as `Type/id`, and `g.runs` the runs that changed one.
const ABOUT: [(&str, &str, &str); 17] = [
    ("runs", "t.id = ANY(g.runs)", "reason = '', message = NULL, settle_note = NULL, evidence = NULL, result = NULL, undo_params = NULL"),
    ("approvals", "t.run_id = ANY(g.runs)", "note = NULL"),
    ("outbox", "t.run_id = ANY(g.runs)", "params = '{}'"),
    ("run_quotes", "t.run_id = ANY(g.runs)", "read_value = NULL, passage = NULL"),
    ("mail_replies", "t.run_id = ANY(g.runs) OR t.object = ANY(g.objects)", "sender = NULL, sent_to = NULL, subject = NULL, body = ''"),
    ("flags", "t.object_type || '/' || t.object_id = ANY(g.objects)", "message = NULL, evidence = NULL, closing_note = NULL"),
    ("work_events", "t.item_id IN (SELECT i.id FROM sepia.work_items i, g WHERE i.object = ANY(g.objects))", "text = NULL"),
    ("questions", "t.item_id IN (SELECT i.id FROM sepia.work_items i, g WHERE i.object = ANY(g.objects))", "text = 'Erased', facts = '[]', names = '{}', answer = NULL"),
    ("work_items", "t.object = ANY(g.objects)", "title = 'Erased', evidence = NULL, outcome = NULL"),
    ("agent_work", "t.object = ANY(g.objects)", "why = NULL"),
    ("agent_notes", "t.object = ANY(g.objects)", "text = 'Erased'"),
    ("public_messages", "t.link_id IN (SELECT l.id FROM sepia.public_links l, g WHERE l.object_type || '/' || l.object_id = ANY(g.objects))", "subject = '', body = ''"),
    (
        "public_links",
        "t.object_type || '/' || t.object_id = ANY(g.objects)",
        "signer_name = NULL, address = '', message = NULL, signed_name = NULL, signed_from = NULL, revoked_at = COALESCE(t.revoked_at, now())",
    ),
    ("quarantine", "t.object_type || '/' || t.object_id = ANY(g.objects)", "source_row = NULL"),
    ("matches", "t.from_type || '/' || t.from_id = ANY(g.objects) OR t.to_type || '/' || t.to_id = ANY(g.objects)", "note = NULL"),
    ("duplicates", "t.object_type || '/' || t.a_id = ANY(g.objects) OR t.object_type || '/' || t.b_id = ANY(g.objects)", "note = NULL"),
    ("eval_set_cases", "t.object_type || '/' || t.object_id = ANY(g.objects)", "note = NULL"),
];

/// Where people, models and other systems write in their own words, and a name or an address is taken out: a table, and
/// each of its columns, with `:j` for one that's JSON. docs/operations.md lists them under "Erasing a person".
const WRITTEN: [(&str, &[&str]); 28] = [
    ("comments", &["text", "facts:j"]),
    ("runs", &["reason", "message", "settle_note", "evidence:j"]),
    ("approvals", &["note"]),
    ("flags", &["message", "evidence:j", "closing_note"]),
    ("work_items", &["title", "evidence:j", "outcome"]),
    ("work_events", &["text"]),
    ("questions", &["text", "facts:j", "answer"]),
    ("agent_work", &["why"]),
    ("agent_notes", &["text"]),
    ("sessions", &["answer:j", "problem"]),
    ("session_turns", &["question", "answer:j", "problem"]),
    ("session_steps", &["message:j", "args:j", "result:j"]),
    ("session_feedback", &["note"]),
    ("agent_eval_results", &["said", "proposed:j"]),
    ("eval_cases", &["question"]),
    ("email_messages", &["subject", "body", "html"]),
    ("mail_replies", &["sender", "subject", "body"]),
    ("mail_messages", &["subject", "body"]),
    ("slack_messages", &["body:j"]),
    ("discord_messages", &["body:j"]),
    ("teams_messages", &["body:j"]),
    ("gaps", &["what", "why"]),
    ("investigations", &["question", "canvas:j", "ended:j"]),
    ("case_items", &["body:j"]),
    ("views", &["title", "spec:j"]),
    ("dashboards", &["title"]),
    ("widgets", &["title", "source:j"]),
    ("watches", &["said", "about:j"]),
];

/// Between two words of a name, and before its first: a space, or a line's end or a tab as JSON writes it.
const BETWEEN: &str = "(?:\\s|\\\\+[nrt])+";
const BEFORE: &str = "(?:(?<![[:alnum:]])|(?<=\\\\[nrt]))";

/// The frozen training data that holds one of these conversations, or what a person is known by. A pair says only which
/// conversation was turned down. The one it preferred is the same person's or agent's, so it's found by whose it was.
const TRAINED_ON: &str = "d.jsonl <> '' AND (
    EXISTS (SELECT 1 FROM regexp_matches(d.jsonl, '\"session_id\":([0-9]+)', 'g') AS m (id) WHERE m.id[1] = ANY($1::bigint[]::text[]))
    OR (d.format = 'dpo' AND EXISTS (SELECT 1 FROM sepia.sessions s WHERE s.id = ANY($1) AND s.started_at <= d.created_at AND position('\"actor_id\":' || to_json(s.actor_id)::text IN d.jsonl) > 0))
    OR d.jsonl ~* ANY($2))";

/// What a person is known by: patterns for their names and addresses, as Postgres reads them, and the addresses.
#[derive(Default)]
pub(crate) struct Known {
    patterns: Vec<String>,
    pub(crate) emails: Vec<String>,
}

/// What clearing somebody's words did, or would do, by count.
#[derive(Default)]
pub(crate) struct Cleared {
    /// Email messages of theirs.
    pub(crate) emails: u64,
    /// Conversations with Ask and agents that read their records.
    pub(crate) conversations: u64,
    /// Runs, signals, tasks and the rest that's about their records.
    pub(crate) about: u64,
    /// What else somebody wrote that named them.
    pub(crate) named: u64,
    /// Frozen training data with one of those conversations, or their name.
    pub(crate) datasets: u64,
}

impl Cleared {
    pub(crate) fn view(&self) -> Value {
        json!({ "emails": self.emails, "conversations": self.conversations, "about": self.about, "named": self.named, "datasets": self.datasets })
    }
}

fn is_an_email(value: &str) -> bool {
    value.split_once('@').is_some_and(|(name, host)| !name.is_empty() && host.contains('.')) && !value.contains(char::is_whitespace)
}

/// A name or an address as a pattern finds it: any space between words, and everything else as it's written.
fn pattern(name: &str) -> String {
    let word = |w: &str| w.chars().map(|c| if c.is_alphanumeric() { c.to_string() } else { format!("\\{c}") }).collect::<String>();
    name.split_whitespace().map(word).collect::<Vec<_>>().join(BETWEEN)
}

impl Engine<'_> {
    /// What the person these records belong to is known by, from what the records and those merged into them hold and
    /// held, and the other names the firm gave them. `start` is the person, whatever it holds.
    pub(crate) fn known_by(&mut self, start: &Address, records: &[Address]) -> Result<Known, Refusal> {
        let ontology = &self.compiled.ontology;
        let mut by_type: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for (ty, id) in records {
            by_type.entry(ty).or_default().push(id);
        }
        let (mut names, mut emails) = (BTreeSet::new(), BTreeSet::new());
        for (ty, ids) in by_type {
            let Some(t) = ontology.object_types.get(ty) else { continue };
            // A thread's subject is no name, and its correspondent may be anybody the firm writes to.
            if sepia_schema::apps::is_a_thread(ontology, ty) {
                continue;
            }
            let texts: Vec<String> = self.personal(ty).into_iter().filter(|p| t.properties.get(p).is_some_and(|p| p.ty == "string")).collect();
            if texts.is_empty() {
                continue;
            }
            let mut ids: Vec<String> = ids.iter().map(|id| id.to_string()).collect();
            let merged = self.rows("SELECT from_id FROM sepia.merges WHERE object_type = $1 AND into_id = ANY($2)", &[&ty, &ids])?;
            ids.extend(merged.iter().map(|r| r.get::<_, String>(0)));
            let mut held: Vec<String> = texts.iter().map(|p| format!("SELECT _id, {}, {} FROM {} WHERE _id = ANY($2)", sepia_schema::text(p), ident(p), table(ty))).collect();
            // Another name is as personal as the record's title.
            if texts.contains(&t.title) {
                held.push(format!("SELECT object_id, {}, name FROM sepia.aliases WHERE object_type = $1 AND object_id = ANY($2)", sepia_schema::text(&t.title)));
            }
            let rows = self.rows(
                &format!(
                    "SELECT DISTINCT COALESCE(g.into_id, x.id), x.property, trim(x.value) FROM (
                         SELECT h.object_id AS id, h.property, unnest(ARRAY[h.old_value #>> '{{}}', h.new_value #>> '{{}}']) AS value FROM sepia.history h
                         WHERE h.object_type = $1 AND h.object_id = ANY($2) AND h.property = ANY($3)
                         UNION ALL {}) x
                     LEFT JOIN sepia.merges g ON g.object_type = $1 AND g.from_id = x.id
                     WHERE trim(x.value) <> ''",
                    held.join(" UNION ALL ")
                ),
                &[&ty, &ids, &texts],
            )?;
            let mut of: BTreeMap<String, (Vec<String>, Vec<String>)> = BTreeMap::new();
            for r in &rows {
                let (id, property, value): (String, String, String) = (r.get(0), r.get(1), r.get(2));
                let one = of.entry(id).or_default();
                if is_an_email(&value) {
                    one.1.push(value.to_lowercase());
                } else if property == t.title && value.split_whitespace().count() > 1 && value.chars().filter(|c| c.is_alphanumeric()).count() >= SHORTEST {
                    one.0.push(value.to_lowercase());
                }
            }
            let mut theirs: Vec<String> = Vec::new();
            for (id, (called, written_to)) in of {
                if !written_to.is_empty() || (ty == start.0 && id == start.1) {
                    theirs.extend(called);
                }
                emails.extend(written_to);
            }
            if !theirs.is_empty() {
                // A name another record of the type has too may be somebody else's.
                let shared = self.rows(
                    &format!(
                        "SELECT lower(trim({0})) FROM {1} WHERE lower(trim({0})) = ANY($1) AND _id <> ALL($2)
                         UNION SELECT lower(trim(name)) FROM sepia.aliases WHERE object_type = $3 AND lower(trim(name)) = ANY($1) AND object_id <> ALL($2)",
                        ident(&t.title),
                        table(ty)
                    ),
                    &[&theirs, &ids, &ty],
                )?;
                let shared: BTreeSet<String> = shared.iter().map(|r| r.get(0)).collect();
                names.extend(theirs.into_iter().filter(|n| !shared.contains(n)));
            }
        }
        // The firm's own mailboxes and people aren't the person's, whatever a record of theirs says.
        let own = self.rows("SELECT lower(address) FROM sepia.mail_people UNION SELECT lower(mailbox) FROM sepia.email_messages WHERE mailbox IS NOT NULL", &[])?;
        for r in &own {
            emails.remove(&r.get::<_, String>(0));
        }
        let every: Vec<String> = names.iter().chain(&emails).map(|n| pattern(n)).collect();
        let patterns = every.chunks(AT_ONCE).map(|some| format!("{BEFORE}({})(?![[:alnum:]])", some.join("|"))).collect();
        Ok(Known { patterns, emails: emails.into_iter().collect() })
    }

    /// The email threads with these addresses, whether or not anybody filed them on a record.
    pub(crate) fn threads_with(&mut self, emails: &[String]) -> Result<Vec<Address>, Refusal> {
        let mut out = Vec::new();
        if emails.is_empty() {
            return Ok(out);
        }
        let ontology = &self.compiled.ontology;
        for ty in ontology.object_types.keys().filter(|ty| sepia_schema::apps::is_a_thread(ontology, ty)) {
            let rows = self.rows(&format!("SELECT _id FROM {} WHERE lower(correspondent) = ANY($1) ORDER BY _id", table(ty)), &[&emails])?;
            out.extend(rows.iter().map(|r| (ty.clone(), r.get(0))));
        }
        Ok(out)
    }

    /// The runs on these records, and any other that changed one.
    pub(crate) fn runs_on(&mut self, records: &[Address]) -> Result<Vec<i64>, Refusal> {
        let (types, ids): (Vec<String>, Vec<String>) = records.iter().cloned().unzip();
        let rows = self.rows(
            "SELECT r.id FROM sepia.runs r WHERE (r.object_type, r.object_id) IN (SELECT * FROM unnest($1::text[], $2::text[]))
             UNION SELECT h.run_id FROM sepia.history h JOIN unnest($1::text[], $2::text[]) AS a (t, i) ON h.object_type = a.t AND h.object_id = a.i WHERE h.run_id IS NOT NULL",
            &[&types, &ids],
        )?;
        Ok(rows.iter().map(|r| r.get(0)).collect())
    }

    /// Clears what Sepia keeps about these records besides their values, and takes what the person is known by out of
    /// what else was written. Without `really`, it changes nothing, and counts what it would.
    pub(crate) fn clear_words(&mut self, records: &[Address], runs: &[i64], known: &Known, really: bool) -> Result<Cleared, Refusal> {
        let mut out = Cleared::default();
        let objects: Vec<String> = records.iter().map(|(t, i)| format!("{t}/{i}")).collect();
        let (types, ids): (Vec<String>, Vec<String>) = records.iter().cloned().unzip();
        // Their messages: every one in a thread of theirs, which is one only they wrote to us in even where the model no
        // longer has threads, and the ones they sent in another.
        let theirs = "(m.thread_type, m.thread_id) IN (SELECT * FROM unnest($1::text[], $2::text[])) OR lower(m.sender) = ANY($3)
            OR (m.thread_type, m.thread_id) IN (SELECT o.thread_type, o.thread_id FROM sepia.email_messages o WHERE o.direction = 'in' GROUP BY 1, 2 HAVING bool_and(lower(o.sender) = ANY($3)))";
        out.emails = self.rows(&format!("SELECT count(*) FROM sepia.email_messages m WHERE ({theirs}) AND (m.sender IS NOT NULL OR m.body <> '' OR m.subject IS NOT NULL)"), &[&types, &ids, &known.emails])?[0].get::<_, i64>(0) as u64;
        // The conversations that read a record of theirs, from the audit log, which says what each call read.
        let sessions: Vec<i64> = self
            .rows("SELECT s.id FROM sepia.sessions s WHERE s.id IN (SELECT substr(a.via, 9)::bigint FROM sepia.audit a WHERE a.via ~ '^session:[0-9]+$' AND a.records && $1) AND EXISTS (SELECT 1 FROM sepia.session_steps t WHERE t.session_id = s.id)", &[&objects])?
            .iter()
            .map(|r| r.get(0))
            .collect();
        out.conversations = sessions.len() as u64;
        // Training data may still hold a conversation whose own words are gone already.
        let ever: Vec<i64> = self
            .rows("SELECT DISTINCT substr(a.via, 9)::bigint FROM sepia.audit a WHERE a.via ~ '^session:[0-9]+$' AND a.records && $1", &[&objects])?
            .iter()
            .map(|r| r.get(0))
            .collect();
        out.datasets = if really {
            self.client.execute(&format!("UPDATE sepia.ft_datasets d SET jsonl = '', examples = 0 WHERE {TRAINED_ON}"), &[&ever, &known.patterns])?
        } else {
            self.rows(&format!("SELECT count(*) FROM sepia.ft_datasets d WHERE {TRAINED_ON}"), &[&ever, &known.patterns])?[0].get::<_, i64>(0) as u64
        };
        if really {
            self.rows(&format!("DELETE FROM sepia.message_passages p USING sepia.email_messages m WHERE m.id = p.message_id AND ({theirs})"), &[&types, &ids, &known.emails])?;
            self.rows(
                &format!("UPDATE sepia.email_messages m SET sender = NULL, recipients = '{{}}', cc = '{{}}', subject = NULL, body = '', html = NULL, files = '[]', warnings = '{{}}' WHERE {theirs}"),
                &[&types, &ids, &known.emails],
            )?;
            self.rows(
                "UPDATE sepia.email_messages SET recipients = ARRAY(SELECT a FROM unnest(recipients) a WHERE lower(a) <> ALL($1)), cc = ARRAY(SELECT a FROM unnest(cc) a WHERE lower(a) <> ALL($1))
                 WHERE EXISTS (SELECT 1 FROM unnest(recipients || cc) a WHERE lower(a) = ANY($1))",
                &[&known.emails],
            )?;
            self.rows("DELETE FROM sepia.mail_image_senders WHERE lower(sender) = ANY($1)", &[&known.emails])?;
            for sql in [
                "DELETE FROM sepia.session_steps WHERE session_id = ANY($1)",
                "DELETE FROM sepia.session_turns WHERE session_id = ANY($1)",
                "UPDATE sepia.session_feedback SET note = '' WHERE session_id = ANY($1)",
                "UPDATE sepia.sessions SET answer = NULL, problem = NULL WHERE id = ANY($1)",
            ] {
                self.rows(sql, &[&sessions])?;
            }
            // Nobody decides on what's gone, and cached widget results recompute on the next read.
            self.rows("UPDATE sepia.runs SET state = 'withdrawn', finished_at = now(), stopped_at = now() WHERE id = ANY($1) AND state = 'waiting'", &[&runs])?;
            self.client.execute("DELETE FROM sepia.widget_cache", &[])?;
        }
        for (name, which, set) in ABOUT {
            let given = "WITH g AS (SELECT $1::text[] AS objects, $2::bigint[] AS runs)";
            // The runs themselves are counted by the caller, which blanks what they were given.
            if !really {
                if !matches!(name, "runs" | "outbox" | "approvals" | "run_quotes" | "work_events") {
                    out.about += self.rows(&format!("{given} SELECT count(*) FROM sepia.{name} t, g WHERE {which}"), &[&objects, &runs])?[0].get::<_, i64>(0) as u64;
                }
                continue;
            }
            let changed = self.client.execute(&format!("{given} UPDATE sepia.{name} t SET {set} FROM g WHERE {which}"), &[&objects, &runs])?;
            if !matches!(name, "runs" | "outbox" | "approvals" | "run_quotes" | "work_events") {
                out.about += changed;
            }
        }
        // What's left names them only in passing.
        for one in &known.patterns {
            if really {
                self.client.execute("DELETE FROM sepia.sets_seen WHERE definition::text ~* $1 OR came_from::text ~* $1", &[one])?;
            }
            for (name, columns) in WRITTEN {
                let said: Vec<String> = columns.iter().map(|c| c.split_once(':').map(|(c, _)| format!("t.{c}::text")).unwrap_or_else(|| format!("t.{c}"))).collect();
                let which = said.iter().map(|c| format!("{c} ~* $1")).collect::<Vec<_>>().join(" OR ");
                if really && name == "email_messages" {
                    // Its passages hold the words as they were. The worker cuts it again.
                    self.client.execute(&format!("DELETE FROM sepia.message_passages p USING sepia.email_messages t WHERE t.id = p.message_id AND ({which})"), &[one])?;
                }
                let changed = if really {
                    let set: Vec<String> = columns.iter().zip(&said).map(|(c, said)| match c.split_once(':') {
                        Some((c, _)) => format!("{c} = regexp_replace({said}, $1, 'Erased', 'gi')::jsonb"),
                        None => format!("{c} = regexp_replace({said}, $1, 'Erased', 'gi')"),
                    }).collect();
                    self.client.execute(&format!("UPDATE sepia.{name} t SET {} WHERE {which}", set.join(", ")), &[one])?
                } else {
                    self.rows(&format!("SELECT count(*) FROM sepia.{name} t WHERE {which}"), &[one])?[0].get::<_, i64>(0) as u64
                };
                out.named += changed;
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::{BETWEEN, is_an_email, pattern};

    #[test]
    fn a_name_is_looked_for_as_its_written() {
        assert_eq!(pattern("Jana  Becker"), format!("Jana{BETWEEN}Becker"));
        assert_eq!(pattern("Müller & Söhne (GmbH)"), format!("Müller{BETWEEN}\\&{BETWEEN}Söhne{BETWEEN}\\(GmbH\\)"));
        assert_eq!(pattern("jana@becker-design.example"), "jana\\@becker\\-design\\.example");
        assert!(is_an_email("jana@becker-design.example"));
        assert!(!is_an_email("write to jana@becker.example") && !is_an_email("@home") && !is_an_email("jana@localhost"));
    }
}
