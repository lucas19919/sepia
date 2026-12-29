//! What changed in the store since a place in its history, so what follows from it is worked out again for that alone
//! rather than for every record: levels, signals and what search finds.
//!
//! Every value and link that a sync, an action or a mailbox writes gets a line in `sepia.history`, in the same
//! transaction. What has none is asked for by itself: records a sync made with nothing in them, merges and erasures.

use postgres::GenericClient;
use postgres::types::Type;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

/// The most lines looked at one by one. Past that, only which properties changed is known.
const MOST_LINES: i64 = 5_000;

/// How far back a line could still have been on its way when a place was taken: its number is given when it's written,
/// and it's seen once its transaction commits, so a later number can be seen first.
const STILL_WRITING: &str = "5 minutes";
const LINES_STILL_WRITING: i64 = 100_000;

/// A place in the history.
#[derive(Debug, Clone, PartialEq)]
pub struct Mark {
    line: i64,
    /// The newest sync then, and when it was taken. A transaction that looks at what it wrote itself has neither.
    taken: Option<(i64, String)>,
}

impl Mark {
    /// The newest line now.
    pub fn now<C: GenericClient>(client: &mut C) -> Result<Mark, postgres::Error> {
        let row = client.query_typed_one("SELECT COALESCE((SELECT max(id) FROM sepia.history), 0), COALESCE((SELECT max(id) FROM sepia.syncs), 0), now()::text", &[])?;
        Ok(Mark { line: row.get(0), taken: Some((row.get(1), row.get(2))) })
    }

    /// Just after a line, for a transaction that looks at what it wrote itself.
    pub fn after(line: i64) -> Mark {
        Mark { line, taken: None }
    }

    /// The later of two places.
    pub fn later(self, other: Option<Mark>) -> Mark {
        match other {
            Some(other) if other.line > self.line => other,
            _ => self,
        }
    }

    /// Where the last sync left off, if everything that follows from the store was brought up to date then, by this
    /// build and for this version of the model. Without one, everything is worked out again.
    pub fn kept<C: GenericClient>(client: &mut C, version: &str, before: Option<i64>) -> Result<Option<Mark>, postgres::Error> {
        let row = client.query_typed_opt(
            "SELECT version, stats -> 'checked' FROM sepia.syncs WHERE $1::bigint IS NULL OR id < $1 ORDER BY id DESC LIMIT 1",
            &[(&before, Type::INT8)],
        )?;
        let Some(row) = row else { return Ok(None) };
        let (its_version, kept): (Option<String>, Option<Value>) = (row.get(0), row.get(1));
        let Some(kept) = kept.filter(|k| its_version.as_deref() == Some(version) && k["build"] == json!(this_build())) else { return Ok(None) };
        Ok(kept["line"].as_i64().zip(kept["sync"].as_i64()).zip(kept["at"].as_str()).map(|((line, sync), at)| Mark { line, taken: Some((sync, at.to_string())) }))
    }

    /// Keeps this place with a sync, for the next one to start from.
    pub fn keep<C: GenericClient>(&self, client: &mut C, sync: i64) -> Result<(), postgres::Error> {
        let Some((newest, at)) = &self.taken else { return Ok(()) };
        let kept = json!({ "checked": { "line": self.line, "sync": newest, "at": at, "build": this_build() } });
        client.execute("UPDATE sepia.syncs SET stats = COALESCE(stats, '{}'::jsonb) || $2 WHERE id = $1", &[&sync, &kept])?;
        Ok(())
    }

    /// SQL for whether a history line `h` came after this place.
    fn since(&self) -> String {
        match &self.taken {
            Some((_, at)) => format!(
                "(h.id > {} OR (h.id > {} AND h.at > {}::timestamptz - interval '{STILL_WRITING}'))",
                self.line,
                self.line - LINES_STILL_WRITING,
                crate::text(at)
            ),
            None => format!("h.id > {}", self.line),
        }
    }
}

/// Which build of Sepia is running. A newer one can work something else out from the same records, so it starts from
/// everything once.
fn this_build() -> String {
    let file = std::env::current_exe().and_then(std::fs::metadata);
    let made = file.as_ref().ok().and_then(|f| f.modified().ok()).and_then(|m| m.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
    format!("{}-{}-{made}", env!("CARGO_PKG_VERSION"), file.map_or(0, |f| f.len()))
}

/// One line of the history: a record's property, or a link it declares, with the record at its other end.
#[derive(Debug)]
pub struct Line {
    pub ty: String,
    pub id: String,
    pub property: String,
    pub far: Option<String>,
}

/// What changed since a place in the history.
#[derive(Debug)]
pub struct Changes {
    since: String,
    /// Each type's properties that changed on some record, and its links, each as `link:name`.
    members: BTreeMap<String, BTreeSet<String>>,
    /// The lines themselves, unless there are too many.
    pub lines: Option<Vec<Line>>,
    /// Something changed without a line for each record: a merge moved links, or an erasure blanked values.
    pub unsaid: bool,
    /// The newest sync at that place, if there has been one since.
    pub synced_since: Option<i64>,
    /// It was another day then, so whatever follows the date may have moved.
    pub another_day: bool,
}

impl Changes {
    pub fn since<C: GenericClient>(client: &mut C, mark: &Mark) -> Result<Changes, postgres::Error> {
        let since = mark.since();
        let mut members: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        let mut count = 0;
        for row in client.query_typed(&format!("SELECT h.object_type, h.property, count(*) FROM sepia.history h WHERE {since} GROUP BY 1, 2"), &[])? {
            members.entry(row.get(0)).or_default().insert(row.get(1));
            count += row.get::<_, i64>(2);
        }
        let mut out = Changes { since, lines: None, unsaid: members.values().any(|m| m.contains("merged_from") || m.contains("merge_undone")), members, synced_since: None, another_day: false };
        if count == 0 {
            out.lines = Some(Vec::new());
        } else if count <= MOST_LINES {
            let sql = format!(
                "SELECT DISTINCT h.object_type, h.object_id, h.property, CASE WHEN h.property LIKE 'link:%' THEN COALESCE(h.new_value, h.old_value) #>> '{{}}' END
                 FROM sepia.history h WHERE {}",
                out.since
            );
            out.lines = Some(client.query_typed(&sql, &[])?.iter().map(|r| Line { ty: r.get(0), id: r.get(1), property: r.get(2), far: r.get(3) }).collect());
        }
        if let Some((sync, at)) = &mark.taken {
            let row = client.query_typed_one(
                &format!(
                    "SELECT EXISTS (SELECT 1 FROM sepia.syncs WHERE id > $1), $2::text::timestamptz::date <> CURRENT_DATE,
                            EXISTS (SELECT 1 FROM sepia.erased_records WHERE erased_at > $2::text::timestamptz - interval '{STILL_WRITING}')"
                ),
                &[(sync, Type::INT8), (at, Type::TEXT)],
            )?;
            out.synced_since = row.get::<_, bool>(0).then_some(*sync);
            out.another_day = row.get(1);
            out.unsaid |= row.get::<_, bool>(2);
        }
        Ok(out)
    }

    /// Nothing changed that has a line of its own.
    pub fn is_empty(&self) -> bool {
        self.members.is_empty()
    }

    /// Whether a type's property changed on any record, or its link, as `link:name`.
    pub fn has(&self, ty: &str, member: &str) -> bool {
        self.members.get(ty).is_some_and(|m| m.contains(member))
    }

    /// SQL giving the type and id of every record with a line since then.
    pub fn records_sql(&self) -> String {
        format!("SELECT DISTINCT h.object_type, h.object_id FROM sepia.history h WHERE {}", self.since)
    }
}
