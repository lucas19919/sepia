//! The other names a record goes by, such as what a customer's own letters call it, or its name before it changed. A
//! person adds one on the record. From then on search finds the record by it, and documents that use it name the record
//! (`crates/worker/src/mentions.rs`).
//!
//! The guard: a name is as confidential as the record's title. It shows to whoever may read that, and only they may add
//! one or take one off. Only a person does either, and each is a call in the audit log.

use super::*;

/// The most other names one record has.
const MOST_NAMES: i64 = 20;
/// How long a name may be, and the fewest letters and digits in one that can be looked for.
const LONGEST: usize = 120;
const SHORTEST: usize = 3;

/// The names kept for a record, under the id it has now.
const OF: &str = "a.object_type = $1 AND (a.object_id = $2 OR a.object_id IN (SELECT from_id FROM sepia.merges WHERE object_type = $1 AND into_id = $2))";

impl Engine<'_> {
    /// The other names of a record, for a reader who may read its title, each with who added it and when.
    pub(super) fn other_names(&mut self, call: &Call<'_>, ty: &str, id: &str) -> Result<Vec<Value>, Refusal> {
        let Some(t) = self.object_type(ty) else { return Ok(Vec::new()) };
        if !self.readable_member(call, ty, &t.title) {
            return Ok(Vec::new());
        }
        let rows = self.rows(&format!("SELECT DISTINCT ON (lower(a.name)) a.name, a.added_by, a.added_at::text FROM sepia.aliases a WHERE {OF} ORDER BY lower(a.name), a.added_at"), &[&ty, &id])?;
        Ok(rows.iter().map(|r| json!({ "name": untrusted(json!(r.get::<_, String>(0))), "by": r.get::<_, String>(1), "at": r.get::<_, String>(2) })).collect())
    }

    /// Adds a name a record also goes by, or takes one off (`remove`), and finds it by it from now on.
    pub(super) fn set_other_name(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        if call.actor.kind != "person" || call.actor.via.is_some() {
            return Err(Refusal::new("people_only", "A person says what else a record is called.", "Ask a person who may read it."));
        }
        let (ty, id) = self.plainly_visible(call, string_arg(args, "object")?)?;
        let (ty, object) = (ty.to_string(), format!("{ty}/{id}"));
        let title = self.object_type(&ty).map(|t| t.title.clone()).ok_or_else(Refusal::not_found)?;
        if !self.readable_member(call, &ty, &title) {
            return Err(Refusal::new("not_cleared", "What this record is called needs more clearance than you have.", "Ask someone who may read its name."));
        }
        let name = string_arg(args, "name")?.split_whitespace().collect::<Vec<_>>().join(" ");
        let like = format!("%{}%", name.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_"));
        if args.get("remove").and_then(Value::as_bool).unwrap_or(false) {
            let gone = self.client.execute(&format!("DELETE FROM sepia.aliases a WHERE {OF} AND lower(a.name) = lower($3)"), &[&ty, &id, &name])?;
            if gone == 0 {
                return Err(Refusal::new("not_found", "This record has no such other name.", "Read the record to see the names it has."));
            }
        } else {
            if name.chars().count() > LONGEST || name.chars().filter(|c| c.is_alphanumeric()).count() < SHORTEST {
                return Err(Refusal::new("bad_name", format!("A name has {SHORTEST} letters or more, and at most {LONGEST} characters."), "Give the name the way it's written, such as in a letter."));
            }
            let row = self.rows(
                &format!("SELECT count(*), COALESCE(bool_or(lower(a.name) = lower($3)), false), (SELECT lower(r.{}) = lower($3) FROM {} r WHERE r._id = $2) FROM sepia.aliases a WHERE {OF}", ident(&title), table(&ty)),
                &[&ty, &id, &name],
            )?;
            let (count, there, own): (i64, bool, Option<bool>) = (row[0].get(0), row[0].get(1), row[0].get(2));
            if there || own == Some(true) {
                return Err(Refusal::new("already_named", "This record has that name already.", "Give another one."));
            }
            if count >= MOST_NAMES {
                return Err(Refusal::new("too_many", format!("A record has at most {MOST_NAMES} other names."), "Take one off first."));
            }
            self.client.execute("INSERT INTO sepia.aliases (object_type, object_id, name, added_by) VALUES ($1, $2, $3, $4) ON CONFLICT DO NOTHING", &[&ty, &id, &name, &call.actor.id])?;
        }
        // Documents that say it are looked through again, for every record they name.
        self.client.execute(
            "UPDATE sepia.documents d SET named_at = NULL WHERE d.title ILIKE $1 OR d.filename ILIKE $1 OR EXISTS (SELECT 1 FROM sepia.document_chunks c WHERE c.document_id = d.id AND c.text ILIKE $1)",
            &[&like],
        )?;
        let compiled = self.compiled;
        sepia_search::index::refresh_records(&mut self.client, compiled, &self.checker, &[(ty.clone(), id.clone())])
            .map_err(|_| Refusal::new("not_saved", "The name couldn't be saved.", "Try again in a moment."))?;
        call.records.push(object.clone());
        Ok(json!({ "object": object, "other_names": self.other_names(call, &ty, &id)? }))
    }
}

/// The tools this answers, as the toolkit lists and runs them (see `crate::tools::Tool`).
pub(crate) const TOOLS: &[Tool] = &[Tool::unlisted("set_other_name", |e, c, a| e.set_other_name(c, a))];
