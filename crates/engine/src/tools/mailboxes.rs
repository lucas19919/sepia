//! The firm's mailboxes on the mail server Sepia runs, and their threads, at the reader's clearance.
//!
//! A thread filed from a mailbox takes the mailbox's level. A personal mailbox's threads, and those of a shared
//! mailbox that names the roles that read it, are held for those readers: every other read sees them one past the top
//! level, so no list, count, search, flag or agent finds them (`sepia.level_floors`). Only this read and `thread` give
//! them, after checking the reader may open the mailbox and is cleared for the thread as it stands without the hold.
//!
//! The guard:
//! - A mailbox the reader may not open is not listed, and naming it is answered as if it weren't there, so nothing
//!   says it exists or how many threads it holds.
//! - A thread is listed only if the reader is cleared for it as its links raise it, as `thread` reads it.

use super::*;

/// The most threads one read of a mailbox gives, newest first.
const MOST_THREADS: i64 = 200;

/// What a mailbox's list, and the thread itself, give of each thread, where its type has it.
pub(crate) const LISTED: [&str; 9] = ["subject", "correspondent", "state", "label", "warned", "last_message_at", "client", "contact", "lead"];

pub fn definition() -> Value {
    json!({
        "name": "mailboxes",
        "description": "The firm's mailboxes you may read, on the mail server Sepia runs: your own, and the shared ones your role reads, each with how many threads you can read in it. Give `address` for one mailbox's threads, newest first, each a record to read with `thread`.",
        "inputSchema": {
            "type": "object",
            "properties": { "address": { "type": "string", "description": "One mailbox's address, as the list gives it." } }
        }
    })
}

/// A mailbox as the store keeps it.
struct Mailbox {
    address: String,
    kind: String,
    owner: Option<String>,
    level: i32,
    roles: Vec<String>,
    shared_with: Vec<String>,
}

impl Engine<'_> {
    fn role_of(&mut self, actor: &crate::actors::Actor) -> Result<Option<String>, Refusal> {
        let rows = self.rows("SELECT role FROM sepia.actors WHERE id = $1", &[&actor.id])?;
        Ok(rows.first().and_then(|r| r.get(0)))
    }

    /// Every mailbox the reader may open.
    fn openable(&mut self, call: &Call<'_>) -> Result<Vec<Mailbox>, Refusal> {
        let there = self.rows("SELECT to_regclass('sepia.managed_mailboxes') IS NOT NULL", &[])?;
        if !there.first().is_some_and(|r| r.get::<_, bool>(0)) {
            return Ok(Vec::new());
        }
        let role = self.role_of(call.actor)?;
        let rows = self.rows(
            "SELECT address, kind, owner, level, reader_roles, shared_with FROM sepia.managed_mailboxes WHERE state = 'active' ORDER BY kind DESC, address",
            &[],
        )?;
        Ok(rows
            .iter()
            .map(|r| Mailbox { address: r.get(0), kind: r.get(1), owner: r.get(2), level: r.get(3), roles: r.get(4), shared_with: r.get(5) })
            .filter(|m| crate::managed::mail::may_open(call.actor, role.as_deref(), &m.kind, m.owner.as_deref(), m.level, &m.roles, &m.shared_with))
            .collect())
    }

    /// Whether the reader may read a thread: as any record, or, if it's held, through a mailbox they may open that
    /// holds it, and cleared for it as it stands without the hold.
    pub(crate) fn may_read_held(&mut self, call: &Call<'_>, ty: &str, id: &str) -> Result<bool, Refusal> {
        if !self.can_read_type(call.actor, ty) || !sepia_schema::apps::is_a_thread(&self.compiled.ontology, ty) {
            return Ok(false);
        }
        let held = self.rows("SELECT DISTINCT substr(why, 9) FROM sepia.level_floors WHERE object_type = $1 AND object_id = $2 AND held AND why LIKE 'mailbox:%'", &[&ty, &id])?;
        if held.is_empty() {
            return Ok(false);
        }
        let open: Vec<String> = self.openable(call)?.into_iter().map(|m| m.address).collect();
        // Every mailbox that holds it must be one the reader may open: a thread in two people's mailboxes is held for
        // each, and read by neither of them through the other's.
        if !held.iter().all(|r| open.contains(&r.get::<_, String>(0))) {
            return Ok(false);
        }
        let ontology = &self.compiled.ontology;
        let level = sepia_schema::open_level(&mut self.client, ontology, ty, id).map_err(|_| Refusal::not_found())?;
        Ok(level.is_some_and(|l| l <= call.actor.clearance.level as i32))
    }

    /// A held thread's title, once `may_read_held` said the reader may read it.
    pub(crate) fn held_title(&mut self, call: &mut Call<'_>, ty: &str, id: &str) -> Result<Value, Refusal> {
        let Some(t) = self.object_type(ty) else { return Ok(Value::Null) };
        let object = format!("{ty}/{id}");
        let column = self.column(call, ty, "r", "title", &t.title, true)?;
        let select = Self::select_list(std::slice::from_ref(&column));
        if select.is_empty() {
            call.withheld.push(format!("{object}.title"));
            return Ok(withheld());
        }
        let rows = self.rows(&format!("SELECT {} FROM {} r WHERE r._id = $1", select.join(", "), table(ty)), &[&id])?;
        let row = rows.first().ok_or_else(Refusal::not_found)?;
        let mut value = Self::read_columns(call, &object, std::slice::from_ref(&column), row, 0)?;
        Ok(value.remove("title").unwrap_or(Value::Null))
    }

    /// What the mailbox's list shows of a thread the reader may read, held or not: each of `names` the type has, as a
    /// property or a link, at the reader's clearance, and withheld where they may not read it.
    pub(crate) fn thread_fields(&mut self, call: &mut Call<'_>, ty: &str, id: &str, names: &[&str]) -> Result<Value, Refusal> {
        let Some(t) = self.object_type(ty) else { return Ok(json!({})) };
        let present: Vec<String> = names.iter().filter(|n| t.properties.contains_key(**n) || t.links.contains_key(**n)).map(|n| n.to_string()).collect();
        let object = format!("{ty}/{id}");
        let mut columns = Vec::new();
        for name in &present {
            columns.push(self.column(call, ty, "r", name, name, true)?);
        }
        let select = Self::select_list(&columns);
        if select.is_empty() {
            for name in &present {
                call.withheld.push(format!("{object}.{name}"));
            }
            return Ok(Value::Object(present.iter().map(|n| (n.clone(), withheld())).collect()));
        }
        let rows = self.rows(&format!("SELECT {} FROM {} r WHERE r._id = $1", select.join(", "), table(ty)), &[&id])?;
        let row = rows.first().ok_or_else(Refusal::not_found)?;
        Ok(Value::Object(Self::read_columns(call, &object, &columns, row, 0)?))
    }

    /// The threads of one mailbox the reader may read, newest first, as `(type, id, last, messages)`.
    fn threads_in(&mut self, call: &Call<'_>, address: &str, limit: i64) -> Result<Vec<(String, String, Option<String>, i64)>, Refusal> {
        let rows = self.rows(
            "SELECT thread_type, thread_id, max(COALESCE(sent_at, read_at))::text, count(*) FROM sepia.email_messages WHERE mailbox = $1
             GROUP BY 1, 2 ORDER BY 3 DESC NULLS LAST, 2 LIMIT $2",
            &[&address, &limit],
        )?;
        let level = call.actor.clearance.level as i32;
        let mut out = Vec::new();
        for r in rows {
            let (ty, id): (String, String) = (r.get(0), r.get(1));
            if !self.can_read_type(call.actor, &ty) {
                continue;
            }
            let open = self.rows(&format!("SELECT 1 FROM {} WHERE _id = $1 AND _level <= $2", table(&ty)), &[&id, &level])?;
            if !open.is_empty() || self.may_read_held(call, &ty, &id)? {
                out.push((ty, id, r.get(2), r.get(3)));
            }
        }
        Ok(out)
    }

    /// `mailboxes`: the mailboxes the reader may open, or one mailbox's threads.
    pub(super) fn mailboxes(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        let boxes = self.openable(call)?;
        let levels = self.compiled.ontology.levels.clone();
        let level_name = |l: i32| levels.get(l.max(0) as usize).cloned().unwrap_or_default();
        if let Some(address) = optional_string(args, "address") {
            let address = address.trim().to_lowercase();
            let Some(mailbox) = boxes.iter().find(|m| m.address == address) else {
                return Err(Refusal::new("not_found", "There's no mailbox with that address that you can read.", "Call `mailboxes` with no address to see the ones you can."));
            };
            let (kind, level) = (mailbox.kind.clone(), mailbox.level);
            let threads = self.threads_in(call, &address, MOST_THREADS)?;
            let mut listed = Vec::new();
            for (ty, id, last, messages) in threads {
                let object = format!("{ty}/{id}");
                call.records.push(object.clone());
                let open = self.rows(&format!("SELECT 1 FROM {} WHERE _id = $1 AND _level <= $2", table(&ty)), &[&id, &(call.actor.clearance.level as i32)])?;
                let title = if open.is_empty() { self.held_title(call, &ty, &id)? } else { self.title_of(call, &ty, &id)? };
                // What the list shows of each, read as the reader may.
                let fields = self.thread_fields(call, &ty, &id, &LISTED)?;
                listed.push(json!({ "object": object, "title": title, "last": last, "messages": messages, "fields": fields }));
            }
            return Ok(json!({ "address": address, "kind": kind, "level": level_name(level), "threads": listed }));
        }
        let mut out = Vec::new();
        for m in &boxes {
            let threads = self.threads_in(call, &m.address, MOST_THREADS)?.len();
            out.push(json!({
                "address": m.address,
                "kind": m.kind,
                "mine": m.owner.as_deref() == Some(call.actor.id.as_str()),
                "level": level_name(m.level),
                "threads": threads,
            }));
        }
        Ok(json!({ "mailboxes": out }))
    }
}

/// The tools this answers, as the toolkit lists and runs them (see `crate::tools::Tool`).
pub(crate) const TOOLS: &[Tool] = &[
    Tool::listed("mailboxes", Who::Anyone, 280, definition, |e, c, a| e.mailboxes(c, a)),
];
