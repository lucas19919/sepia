//! Work: something that needs handling, owned by one person, team or agent until it's done. Rule
//! flags open and resolve their own work in `sepia_actions::flags::work_from_flags`; everything else is here: the
//! inbox, opening work on a record, notes, handing over and closing.
//!
//! Every read goes through the guard. An item is seen only by someone who may read its record at the item's level,
//! and an item from a rule only by someone who may see that rule's flag on that record. A title, note or outcome is
//! shown as written only to readers cleared at least as high as whoever wrote it, and an outcome is marked untrusted,
//! since it's a person's words, not Sepia's.

use crate::tools::{Tool, Who};
use crate::actors;
use crate::engine::{Call, Engine, Refusal};
use crate::tools::{optional_string, string_arg};
use sepia_ontology::check::Need;
use sepia_schema::{table, text};
use serde_json::{Value, json};

const OPEN_STATES: [&str; 3] = ["open", "in_progress", "waiting"];
const LONGEST_TITLE: usize = 200;
const LONGEST_NOTE: usize = 4000;
const MOST_LISTED: i64 = 200;

fn missing() -> Refusal {
    Refusal::new("not_found", "There's no such piece of work, or you can't read it.", "Use `work` to find your work.")
}

fn int_arg(args: &Value, name: &str) -> Result<i64, Refusal> {
    args.get(name).and_then(Value::as_i64).ok_or_else(|| Refusal::new("missing_argument", format!("`{name}` is required, as a number."), format!("Give `{name}`.")))
}

/// One item as it's stored.
struct Item {
    id: i64,
    object: String,
    origin: String,
    made_by: String,
    owner_kind: Option<String>,
    owner: Option<String>,
    state: String,
}

const ITEM_COLUMNS: &str = "w.id, w.object, w.flag_id, w.title, w.origin, w.made_by, w.owner_kind, w.owner, w.state, w.due_at::text, (w.due_at < now() AND w.state IN ('open', 'in_progress', 'waiting')), w.created_at::text, w.closed_at::text, w.outcome, w.evidence, w.writer_level, w.writer_compartments, f.severity, f.evidence,     COALESCE(w.outcome_level, (SELECT e.level FROM sepia.work_events e WHERE e.item_id = w.id AND e.kind = 'note' AND e.text = w.outcome ORDER BY e.id DESC LIMIT 1), CASE WHEN w.state = 'resolved' THEN 0 ELSE 1000 END),     COALESCE(w.outcome_compartments, (SELECT e.compartments FROM sepia.work_events e WHERE e.item_id = w.id AND e.kind = 'note' AND e.text = w.outcome ORDER BY e.id DESC LIMIT 1), '{}')";

impl Engine<'_> {
    /// The rules of a type whose flags the actor may see, and the condition on `f` and the record `r` that hides the
    /// rest. A rule's flag is seen by an actor who may read everything the rule reads, unless it reads, through a link, a
    /// record they can't; or by one who may read the path that explains it, when it has one, even if its rule reads more
    /// (evidence clearance per path, `sepia_actions::evidence`). The caller checks the flag's own level, which is its
    /// path's when it has one.
    pub(crate) fn rule_reach(&mut self, call: &mut Call<'_>, ty: &str) -> Result<(Vec<String>, String), Refusal> {
        let compiled = self.compiled;
        let Some(t) = compiled.ontology.object_types.get(ty) else { return Ok((Vec::new(), String::new())) };
        let (mut readable, mut unread) = (vec![sepia_actions::flags::QUARANTINED.to_string()], Vec::new());
        for (name, rule) in &t.rules {
            // A threshold's signal is on a group of records, worked out at the rule's own requirement, so whoever is
            // cleared for that may see it, with no record of it to reach.
            if rule.kind == "threshold" && call.actor.clearance.covers(&self.checker.member_need(ty, name)) {
                readable.push(name.clone());
                continue;
            }
            let Some(when) = rule.when.as_deref().filter(|_| rule.kind == "flag") else { continue };
            readable.push(name.clone());
            if !call.actor.clearance.covers(&self.checker.member_need(ty, name)) {
                unread.push(format!("f.rule = {}", text(name)));
            } else if let Some(reach) = self.column(call, ty, "r", name, when, true)?.reach {
                unread.push(format!("(f.rule = {} AND {reach})", text(name)));
            }
        }
        let hidden = if unread.is_empty() {
            String::new()
        } else {
            format!(" AND NOT (f.kind = 'rule' AND ({}) AND NOT {})", unread.join(" OR "), self.path_seen(call))
        };
        Ok((readable, hidden))
    }

    /// The condition on a flag `f` that it carries the path that explains it, and the actor may read every record on
    /// it now.
    pub(crate) fn path_seen(&self, call: &Call<'_>) -> String {
        let level = call.actor.clearance.level;
        let above: Vec<String> = self
            .compiled
            .ontology
            .object_types
            .keys()
            .map(|ty| {
                format!(
                    "EXISTS (SELECT 1 FROM {} x WHERE x._id IN (SELECT jsonb_array_elements_text(f.evidence -> 'ids' -> {})) AND x._level > {level})",
                    table(ty),
                    text(ty)
                )
            })
            .collect();
        format!("(jsonb_typeof(f.evidence -> 'path') = 'array' AND NOT ({}))", if above.is_empty() { "FALSE".to_string() } else { above.join(" OR ") })
    }

    /// The conditions on `w`, its record `r` and its flag `f` under which the actor sees an item of this type.
    pub(crate) fn work_seen(&mut self, call: &mut Call<'_>, ty: &str) -> Result<String, Refusal> {
        let (readable, hidden) = self.rule_reach(call, ty)?;
        let level = call.actor.clearance.level;
        let held: Vec<String> = call.actor.clearance.compartments.iter().map(|c| text(c)).collect();
        let rules: Vec<String> = readable.iter().map(|r| text(r)).collect();
        Ok(format!(
            "w.object LIKE {prefix} AND (r._level <= {level} OR (r._id IS NULL AND w.object LIKE {group} AND f.id IS NOT NULL))
             AND w.level <= {level} AND w.compartments <@ ARRAY[{held}]::text[]
             AND (w.flag_id IS NULL OR (f.rule = ANY(ARRAY[{rules}]::text[]){hidden}))",
            prefix = text(&format!("{ty}/%")),
            group = text(&format!("{ty}/{}%", sepia_actions::flags::GROUP)),
            held = held.join(", "),
            rules = rules.join(", "),
        ))
    }

    /// The records an item is on, with its flag: a record, or for a threshold's signal, a group of records, which has
    /// no record of its own, so `r` is empty for it and `work_seen` lets it through on the flag alone.
    pub(crate) fn work_from(&self, ty: &str) -> String {
        format!(
            "FROM sepia.work_items w
             LEFT JOIN sepia.merges m ON m.object_type = {ty_text} AND m.from_id = substr(w.object, {cut})
             LEFT JOIN {target} r ON r._id = COALESCE(m.into_id, substr(w.object, {cut}))
             LEFT JOIN sepia.flags f ON f.id = w.flag_id",
            ty_text = text(ty),
            cut = ty.len() + 2,
            target = table(ty),
        )
    }

    /// Whether the actor wrote at least as high as this, so it may see what was written as written.
    pub(crate) fn sees_writing(call: &Call<'_>, level: i32, compartments: &[String]) -> bool {
        call.actor.clearance.covers(&Need { level: level.max(0) as usize, compartments: compartments.iter().cloned().collect() })
    }

    /// An item the actor may see, as stored.
    fn seen_item(&mut self, call: &mut Call<'_>, id: i64) -> Result<Item, Refusal> {
        let rows = self.rows("SELECT object FROM sepia.work_items WHERE id = $1", &[&id])?;
        let object: String = rows.first().ok_or_else(missing)?.get(0);
        let ty = object.split_once('/').map(|(t, _)| t.to_string()).ok_or_else(missing)?;
        if !self.can_read_type(call.actor, &ty) {
            return Err(missing());
        }
        let seen = self.work_seen(call, &ty)?;
        let from = self.work_from(&ty);
        let rows = self.rows(
            &format!("SELECT w.id, w.object, w.origin, w.made_by, w.owner_kind, w.owner, w.state {from} WHERE w.id = $1 AND {seen}"),
            &[&id],
        )?;
        let row = rows.first().ok_or_else(missing)?;
        Ok(Item {
            id: row.get(0),
            object: row.get(1),
            origin: row.get(2),
            made_by: row.get(3),
            owner_kind: row.get(4),
            owner: row.get(5),
            state: row.get(6),
        })
    }

    /// Whether the actor may change an item: it's theirs or their team's, they made it, nobody owns it yet, or they
    /// may manage. Seeing it comes first.
    fn may_change(&mut self, call: &Call<'_>, item: &Item) -> Result<bool, Refusal> {
        let me = &call.actor.id;
        if item.owner.is_none() || &item.made_by == me || item.owner.as_ref() == Some(me) || crate::manager::may_manage(self, call.actor) {
            return Ok(true);
        }
        if item.owner_kind.as_deref() == Some("team") {
            let team = item.owner.clone().unwrap_or_default();
            return Ok(!self.rows("SELECT 1 FROM sepia.team_members WHERE team_id = $1 AND person = $2", &[&team, me])?.is_empty());
        }
        Ok(false)
    }

    fn event(&mut self, call: &Call<'_>, item: i64, kind: &str, text: Option<&str>) -> Result<(), Refusal> {
        let level = call.actor.clearance.level as i32;
        let held: Vec<String> = call.actor.clearance.compartments.iter().cloned().collect();
        let (level, held) = if text.is_some() { (level, held) } else { (0, Vec::new()) };
        self.rows(
            "INSERT INTO sepia.work_events (item_id, actor, kind, text, level, compartments) VALUES ($1, $2, $3, $4, $5, $6) RETURNING 1",
            &[&item, &call.actor.id, &kind, &text, &level, &held],
        )?;
        Ok(())
    }

    /// What reading a piece of work takes: its own level, its record's and its type's. A rule's work is at its flag's
    /// level, which can be below its record's, so the record's is taken too, as the inbox and the queue take it.
    fn work_need(&mut self, item: &Item) -> Result<Need, Refusal> {
        let ty = item.object.split_once('/').map(|(t, _)| t.to_string()).ok_or_else(missing)?;
        let from = self.work_from(&ty);
        let rows = self.rows(&format!("SELECT w.level, w.compartments, r._level {from} WHERE w.id = $1"), &[&item.id])?;
        let row = rows.first().ok_or_else(missing)?;
        let (level, compartments, record): (i32, Vec<String>, Option<i32>) = (row.get(0), row.get(1), row.get(2));
        let mut need = Need { level: level.max(record.unwrap_or(0)).max(0) as usize, compartments: compartments.into_iter().collect() };
        need.join(&self.checker.read_need(&ty));
        Ok(need)
    }

    /// A new owner has to exist and be able to read the item, or the work would sit where nobody can see it.
    fn check_owner(&mut self, need: &Need, kind: &str, owner: &str) -> Result<(), Refusal> {
        let nobody = || Refusal::new("bad_owner", format!("There's no {kind} called `{owner}` who can read this."), "Hand it to someone cleared for the record.");
        match kind {
            "team" => {
                let members: Vec<String> = self.rows("SELECT person FROM sepia.team_members WHERE team_id = $1", &[&owner])?.iter().map(|r| r.get(0)).collect();
                if members.is_empty() {
                    return Err(nobody());
                }
                for person in members {
                    if let Ok(actor) = actors::current(&mut self.client, &self.compiled.ontology, &person)
                        && actor.clearance.covers(need)
                    {
                        return Ok(());
                    }
                }
                Err(nobody())
            }
            "person" | "agent" => {
                let actor = actors::current(&mut self.client, &self.compiled.ontology, owner).map_err(|_| nobody())?;
                if actor.kind != kind || !actor.clearance.covers(need) {
                    return Err(nobody());
                }
                Ok(())
            }
            _ => Err(Refusal::new("bad_owner", "An owner is a person, a team or an agent.", "Set `owner_kind` to person, team or agent.")),
        }
    }

    /// A threshold's group, as an item's record is shown: its key in words, or a record's title as the reader may read
    /// it, when the group is a record.
    fn group_title(&mut self, call: &mut Call<'_>, evidence: Option<&Value>) -> Result<Value, Refusal> {
        if let Some(e) = evidence
            && e["group_is_a_record"] == true
            && let Some((of, id)) = e["group"].as_str().and_then(|g| g.split_once('/'))
        {
            if !self.can_read_type(call.actor, of) {
                return Ok(crate::engine::withheld());
            }
            return self.title_of(call, of, id).or_else(|_| Ok(crate::engine::withheld()));
        }
        Ok(json!(group_words(evidence)))
    }

    /// One item as the actor may see it, with the title and notes as written only to those cleared for the writer.
    fn item_json(&mut self, call: &mut Call<'_>, ty: &str, row: &postgres::Row) -> Result<Value, Refusal> {
        self.item_json_with(call, ty, row, true)
    }

    /// One item, with its record's title read only if `titled`, since a long queue lists only some of what it reads.
    fn item_json_with(&mut self, call: &mut Call<'_>, ty: &str, row: &postgres::Row, titled: bool) -> Result<Value, Refusal> {
        let object: String = row.get(1);
        let id = object.split_once('/').map(|(_, id)| id.to_string()).unwrap_or_default();
        let title: String = row.get(3);
        let origin: String = row.get(4);
        let writer_level: i32 = row.get(15);
        let writer_compartments: Vec<String> = row.get(16);
        let compiled = self.compiled;
        let rule = (origin == "rule").then(|| compiled.ontology.object_types.get(ty).and_then(|t| t.rules.get(&title))).flatten();
        let shown_title = if origin == "rule" || Self::sees_writing(call, writer_level, &writer_compartments) { json!(title) } else { crate::engine::withheld() };
        let mut item = json!({
            "id": row.get::<_, i64>(0),
            "object": object,
            "record": if id.starts_with(sepia_actions::flags::GROUP) { self.group_title(call, row.get::<_, Option<Value>>(18).as_ref())? } else if titled { self.title_of(call, ty, &id)? } else { Value::Null },
            "title": shown_title,
            "origin": origin,
            "made_by": row.get::<_, String>(5),
            "owner_kind": row.get::<_, Option<String>>(6),
            "owner": row.get::<_, Option<String>>(7),
            "state": row.get::<_, String>(8),
            "due_at": row.get::<_, Option<String>>(9),
            "overdue": row.get::<_, Option<bool>>(10).unwrap_or(false),
            "created_at": row.get::<_, String>(11),
            "closed_at": row.get::<_, Option<String>>(12),
        });
        // How it ended is its closer's words: read at their clearance, as the note its closing wrote is.
        if let Some(outcome) = row.get::<_, Option<String>>(13) {
            let (level, compartments): (i32, Vec<String>) = (row.get(19), row.get(20));
            item["outcome"] = if Self::sees_writing(call, level, &compartments) { crate::engine::untrusted(json!(outcome)) } else { crate::engine::withheld() };
        } else {
            item["outcome"] = Value::Null;
        }
        if let Some(rule) = rule {
            item["rule"] = json!(title);
            item["meaning"] = json!(rule.meaning);
            item["suggests"] = json!(rule.suggests);
            item["severity"] = json!(row.get::<_, Option<String>>(17));
        }
        if id.starts_with(sepia_actions::flags::GROUP)
            && let Some(found) = row.get::<_, Option<Value>>(18)
        {
            item["group"] = group_view(&found);
        }
        if let Some(evidence) = row.get::<_, Option<Value>>(14) {
            item["evidence"] = if Self::sees_writing(call, writer_level, &writer_compartments) { evidence } else { crate::engine::withheld() };
        }
        call.records.push(object);
        Ok(item)
    }

    /// The work the actor may see: theirs and their teams', nobody's yet, agents', or all of it; open or closed; on
    /// one record or everywhere. With `id`, one item and its thread.
    pub(crate) fn work(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        if let Some(id) = args.get("id").and_then(Value::as_i64) {
            return self.work_item(call, id);
        }
        let whose = optional_string(args, "owner").unwrap_or("me");
        let state = optional_string(args, "state").unwrap_or("open");
        let only = match optional_string(args, "object") {
            Some(object) => {
                let (ty, id) = self.visible(call, object)?;
                Some(format!("{ty}/{id}"))
            }
            None => None,
        };
        let limit = args.get("limit").and_then(Value::as_i64).unwrap_or(50).clamp(1, MOST_LISTED);
        let me = text(&call.actor.id);
        let owner = match whose {
            "me" => format!(
                "((w.owner_kind IN ('person', 'agent') AND w.owner = {me}) OR (w.owner_kind = 'team' AND w.owner IN (SELECT team_id FROM sepia.team_members WHERE person = {me})))"
            ),
            "unowned" => "w.owner IS NULL".to_string(),
            "agents" => "w.owner_kind = 'agent'".to_string(),
            "made" => format!("w.made_by = {me}"),
            // What one agent owns or opened, for its page.
            agent if agent.starts_with("agent:") => {
                let agent = text(&agent["agent:".len()..]);
                format!("((w.owner_kind = 'agent' AND w.owner = {agent}) OR w.made_by = {agent})")
            }
            "all" => "true".to_string(),
            other => {
                return Err(Refusal::new("bad_owner", format!("`{other}` isn't a way to pick work."), "Use me, unowned, agents, made, all, or agent: and an agent's name."));
            }
        };
        let states = match state {
            "open" => "w.state IN ('open', 'in_progress', 'waiting')",
            "closed" => "w.state IN ('done', 'resolved', 'dropped')",
            "all" => "true",
            other => return Err(Refusal::new("bad_state", format!("`{other}` isn't a state to list."), "Use open, closed or all.")),
        };
        let place = only.as_ref().map(|o| format!(" AND w.object = {}", text(o))).unwrap_or_default();
        let compiled = self.compiled;
        let with = self.types_of(&format!("SELECT DISTINCT split_part(w.object, '/', 1) FROM sepia.work_items w WHERE {states}"), &[])?;
        let mut found: Vec<(bool, Option<String>, i64, Value)> = Vec::new();
        let mut total = 0i64;
        let mut overdue = 0i64;
        for ty in compiled.ontology.object_types.keys() {
            if !with.contains(ty) || !self.can_read_type(call.actor, ty) || only.as_ref().is_some_and(|o| !o.starts_with(&format!("{ty}/"))) {
                continue;
            }
            let seen = self.work_seen(call, ty)?;
            let from = self.work_from(ty);
            let wheres = format!("{seen} AND {owner} AND {states}{place}");
            let counted = self.rows(&format!("SELECT count(*), count(*) FILTER (WHERE w.due_at < now() AND w.state IN ('open', 'in_progress', 'waiting')) {from} WHERE {wheres}"), &[])?;
            total += counted[0].get::<_, i64>(0);
            overdue += counted[0].get::<_, i64>(1);
            let rows = self.rows(&format!("SELECT {ITEM_COLUMNS} {from} WHERE {wheres} ORDER BY w.due_at NULLS LAST, w.id DESC LIMIT {limit}"), &[])?;
            let objects: Vec<String> = rows.iter().map(|row| row.get(1)).collect();
            let titles = self.titles_by_object(call, &objects)?;
            for row in &rows {
                let late = row.get::<_, Option<bool>>(10).unwrap_or(false);
                let due: Option<String> = row.get(9);
                let id: i64 = row.get(0);
                let mut item = self.item_json_with(call, ty, row, false)?;
                // One on a threshold's group is named already, and isn't a record.
                if let Some(title) = item["object"].as_str().and_then(|object| titles.get(object)) {
                    item["record"] = title.clone();
                }
                found.push((late, due, id, item));
            }
        }
        // Overdue first, then by due date, then newest.
        found.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| match (&a.1, &b.1) {
            (Some(x), Some(y)) => x.cmp(y),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => b.2.cmp(&a.2),
        }));
        found.truncate(limit as usize);
        Ok(json!({ "total": total, "overdue": overdue, "work": found.into_iter().map(|(_, _, _, item)| item).collect::<Vec<_>>() }))
    }

    /// The open work that waits on the actor, for the decisions queue: theirs, their teams', and what nobody owns yet,
    /// each as `work` shows it but without its record's title, with whether it's someone asking for access. At most `most` of each type, oldest due
    /// first, and whether there were more.
    pub(crate) fn work_waiting(&mut self, call: &mut Call<'_>, most: i64) -> Result<(Vec<(Value, bool)>, bool), Refusal> {
        let me = text(&call.actor.id);
        let owner = format!(
            "(w.owner IS NULL OR (w.owner_kind = 'person' AND w.owner = {me}) OR (w.owner_kind = 'team' AND w.owner IN (SELECT team_id FROM sepia.team_members WHERE person = {me})))"
        );
        let compiled = self.compiled;
        let (mut out, mut more) = (Vec::new(), false);
        let with = self.types_of("SELECT DISTINCT split_part(object, '/', 1) FROM sepia.work_items WHERE state IN ('open', 'in_progress', 'waiting')", &[])?;
        for ty in compiled.ontology.object_types.keys() {
            if !with.contains(ty) || !self.can_read_type(call.actor, ty) {
                continue;
            }
            let seen = self.work_seen(call, ty)?;
            let from = self.work_from(ty);
            let rows = self.rows(
                &format!(
                    "SELECT {ITEM_COLUMNS}, EXISTS (SELECT 1 FROM sepia.work_events e WHERE e.item_id = w.id AND e.kind = 'access_asked')
                     {from} WHERE {seen} AND {owner} AND w.state IN ('open', 'in_progress', 'waiting')
                     ORDER BY w.due_at NULLS LAST, w.id LIMIT {}",
                    most + 1
                ),
                &[],
            )?;
            more |= rows.len() as i64 > most;
            for row in rows.iter().take(most as usize) {
                let access: bool = row.get(21);
                let item = self.item_json_with(call, ty, row, false)?;
                out.push((item, access));
            }
        }
        Ok((out, more))
    }

    fn work_item(&mut self, call: &mut Call<'_>, id: i64) -> Result<Value, Refusal> {
        let item = self.seen_item(call, id)?;
        let ty = item.object.split_once('/').map(|(t, _)| t.to_string()).unwrap_or_default();
        let from = self.work_from(&ty);
        let row = self.rows(&format!("SELECT {ITEM_COLUMNS} {from} WHERE w.id = $1"), &[&id])?;
        let mut out = self.item_json(call, &ty, &row[0])?;
        let level = call.actor.clearance.level as i32;
        let held: Vec<String> = call.actor.clearance.compartments.iter().cloned().collect();
        let events = self.rows(
            "SELECT at::text, actor, kind, CASE WHEN level <= $2 AND compartments <@ $3 THEN text END, level <= $2 AND compartments <@ $3, run_id, session_id
             FROM sepia.work_events WHERE item_id = $1 ORDER BY id",
            &[&id, &level, &held],
        )?;
        out["thread"] = json!(events
            .iter()
            .map(|e| {
                let seen: bool = e.get(4);
                json!({
                    "at": e.get::<_, String>(0),
                    "actor": e.get::<_, String>(1),
                    "kind": e.get::<_, String>(2),
                    "text": if seen { json!(e.get::<_, Option<String>>(3)) } else { crate::engine::withheld() },
                    "run": e.get::<_, Option<i64>>(5),
                    "session": e.get::<_, Option<i64>>(6),
                })
            })
            .collect::<Vec<_>>());
        out["may_change"] = json!(self.may_change(call, &item)?);
        Ok(out)
    }

    /// Opens a piece of work on a record. An agent opening what it already has open on that record adds a note to it
    /// instead, so a run every morning doesn't repeat itself.
    pub(crate) fn open_work(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        let (ty, id) = self.visible(call, string_arg(args, "object")?)?;
        let object = format!("{ty}/{id}");
        let title = string_arg(args, "title")?.trim();
        if title.is_empty() || title.chars().count() > LONGEST_TITLE {
            return Err(Refusal::new("bad_title", format!("Say what needs doing in at most {LONGEST_TITLE} characters."), "Write a short title."));
        }
        let evidence = args.get("evidence").filter(|e| !e.is_null()).cloned();
        if evidence.as_ref().is_some_and(|e| e.to_string().len() > 20_000) {
            return Err(Refusal::new("bad_evidence", "The evidence is too long to keep.", "Keep the reads or path that matter."));
        }
        let record_level: i32 = self.rows(&format!("SELECT _level FROM {} WHERE _id = $1", table(ty)), &[&id])?[0].get(0);
        let (writer_level, writer_compartments) = (call.actor.clearance.level as i32, call.actor.clearance.compartments.iter().cloned().collect::<Vec<_>>());
        // What an agent read to find it is only for those cleared as it is.
        let (level, compartments) = if evidence.is_some() { (record_level.max(writer_level), writer_compartments.clone()) } else { (record_level, Vec::new()) };
        if call.actor.kind == "agent" {
            let open = self.rows(
                "SELECT id FROM sepia.work_items WHERE made_by = $1 AND object = $2 AND title = $3 AND state IN ('open', 'in_progress', 'waiting')",
                &[&call.actor.id, &object, &title],
            )?;
            if let Some(row) = open.first() {
                let item: i64 = row.get(0);
                let note = optional_string(args, "note").unwrap_or("Found again.");
                self.event(call, item, "note", Some(note))?;
                call.records.push(object.clone());
                return Ok(json!({ "work": item, "already_open": true, "object": object }));
            }
        }
        let mut need = Need { level: level.max(0) as usize, compartments: compartments.iter().cloned().collect() };
        need.join(&self.checker.read_need(ty));
        let owner_kind = optional_string(args, "owner_kind");
        let owner = optional_string(args, "owner");
        let (owner_kind, owner) = match (owner_kind, owner) {
            (Some(kind), Some(owner)) => {
                self.check_owner(&need, kind, owner)?;
                (Some(kind.to_string()), Some(owner.to_string()))
            }
            (None, None) if call.actor.kind == "person" => (Some("person".to_string()), Some(call.actor.id.clone())),
            // An agent's finding goes to whoever it works for, if they can read it, and otherwise to nobody yet, for
            // whoever may manage.
            (None, None) => match call.actor.works_for.clone() {
                Some(person) if self.check_owner(&need, "person", &person).is_ok() => (Some("person".to_string()), Some(person)),
                _ => (None, None),
            },
            _ => return Err(Refusal::new("bad_owner", "Give both `owner_kind` and `owner`, or neither.", "Name who owns it, or leave both out.")),
        };
        let due_days = args.get("due_days").and_then(Value::as_f64).filter(|d| (0.0..=365.0).contains(d));
        let origin = if call.actor.kind == "person" && call.actor.via.is_none() { "person" } else { "agent" };
        let rows = self.rows(
            "INSERT INTO sepia.work_items (object, title, origin, made_by, owner_kind, owner, due_at, evidence, level, compartments, writer_level, writer_compartments)
             VALUES ($1, $2, $3, $4, $5, $6, CASE WHEN $7::float8 IS NULL THEN NULL ELSE now() + make_interval(secs => $7 * 86400) END, $8, $9, $10, $11, $12) RETURNING id",
            &[&object, &title, &origin, &call.actor.id, &owner_kind, &owner, &due_days, &evidence, &level, &compartments, &writer_level, &writer_compartments],
        )?;
        let item: i64 = rows[0].get(0);
        self.event(call, item, "opened", optional_string(args, "note"))?;
        call.records.push(object.clone());
        Ok(json!({ "work": item, "object": object, "owner_kind": owner_kind, "owner": owner }))
    }

    /// A note, a new state or a new due date on work the actor may change.
    pub(crate) fn update_work(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        let item = self.seen_item(call, int_arg(args, "id")?)?;
        if !self.may_change(call, &item)? {
            return Err(Refusal::new("not_yours", "This work belongs to someone else.", "Add it to your own work, or ask its owner."));
        }
        let mut changed = Vec::new();
        if let Some(note) = optional_string(args, "note").map(str::trim).filter(|n| !n.is_empty()) {
            if note.chars().count() > LONGEST_NOTE {
                return Err(Refusal::new("bad_note", format!("A note is at most {LONGEST_NOTE} characters."), "Write it shorter."));
            }
            self.event(call, item.id, "note", Some(note))?;
            changed.push("note");
        }
        if let Some(state) = optional_string(args, "state") {
            let reopening = !OPEN_STATES.contains(&item.state.as_str());
            if !OPEN_STATES.contains(&state) {
                return Err(Refusal::new("bad_state", "Work is open, in progress or waiting. Closing it says how it ended.", "Use `close_work` to close it."));
            }
            if reopening && item.origin == "rule" && item.state == "resolved" {
                return Err(Refusal::new("resolved", "The data resolved this. It opens again by itself if its rule holds again.", "Open new work if something's still to do."));
            }
            self.rows("UPDATE sepia.work_items SET state = $2, closed_at = NULL, outcome = CASE WHEN $3 THEN NULL ELSE outcome END WHERE id = $1 RETURNING 1", &[&item.id, &state, &reopening])?;
            self.event(call, item.id, "state", None)?;
            self.rows("UPDATE sepia.work_events SET text = $2 WHERE id = (SELECT max(id) FROM sepia.work_events WHERE item_id = $1) RETURNING 1", &[&item.id, &state])?;
            changed.push("state");
        }
        if let Some(days) = args.get("due_days").and_then(Value::as_f64) {
            if !(0.0..=365.0).contains(&days) {
                return Err(Refusal::new("bad_due", "`due_days` is from 0 to 365.", "Say how many days from now."));
            }
            self.rows("UPDATE sepia.work_items SET due_at = now() + make_interval(secs => $2 * 86400) WHERE id = $1 RETURNING 1", &[&item.id, &days])?;
            changed.push("due");
        }
        if changed.is_empty() {
            return Err(Refusal::new("nothing_to_change", "Give a note, a state or a due date.", "Say what changes."));
        }
        call.records.push(item.object.clone());
        Ok(json!({ "work": item.id, "changed": changed }))
    }

    /// Gives work to another person, team or agent, who has to be able to read it.
    pub(crate) fn hand_over(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        let item = self.seen_item(call, int_arg(args, "id")?)?;
        if !self.may_change(call, &item)? {
            return Err(Refusal::new("not_yours", "This work belongs to someone else.", "Ask its owner to hand it over."));
        }
        let kind = string_arg(args, "owner_kind")?;
        let owner = string_arg(args, "owner")?;
        let need = self.work_need(&item)?;
        self.check_owner(&need, kind, owner)?;
        self.rows("UPDATE sepia.work_items SET owner_kind = $2, owner = $3 WHERE id = $1 RETURNING 1", &[&item.id, &kind, &owner])?;
        let note = optional_string(args, "note").map(str::trim).filter(|n| !n.is_empty());
        self.event(call, item.id, "assigned", Some(&format!("{kind}:{owner}")))?;
        if let Some(note) = note {
            self.event(call, item.id, "note", Some(note))?;
        }
        call.records.push(item.object.clone());
        Ok(json!({ "work": item.id, "owner_kind": kind, "owner": owner }))
    }

    /// Closes work with how it ended. Only a person does, since closing is a judgement.
    pub(crate) fn close_work(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        if call.actor.kind != "person" || call.actor.via.is_some() {
            return Err(Refusal::new("people_only", "Only a person closes work, because closing it is a judgement.", "Add a note and hand it to a person."));
        }
        let item = self.seen_item(call, int_arg(args, "id")?)?;
        if !self.may_change(call, &item)? {
            return Err(Refusal::new("not_yours", "This work belongs to someone else.", "Ask its owner to close it."));
        }
        if !OPEN_STATES.contains(&item.state.as_str()) {
            return Err(Refusal::new("already_closed", "This work is already closed.", "Open new work if something's still to do."));
        }
        let outcome = string_arg(args, "outcome")?.trim();
        if outcome.is_empty() || outcome.chars().count() > LONGEST_NOTE {
            return Err(Refusal::new("bad_outcome", "Say how it ended, in a sentence.", "Write what was done."));
        }
        let state = if args.get("dropped").and_then(Value::as_bool).unwrap_or(false) { "dropped" } else { "done" };
        let (level, compartments) = (call.actor.clearance.level as i32, call.actor.clearance.compartments.iter().cloned().collect::<Vec<_>>());
        self.rows(
            "UPDATE sepia.work_items SET state = $2, closed_at = now(), outcome = $3, outcome_level = $4, outcome_compartments = $5 WHERE id = $1 RETURNING 1",
            &[&item.id, &state, &outcome, &level, &compartments],
        )?;
        self.event(call, item.id, "state", Some(state))?;
        self.event(call, item.id, "note", Some(outcome))?;
        call.records.push(item.object.clone());
        Ok(json!({ "work": item.id, "state": state }))
    }

    /// Asks for access to a record, or to one of its values, as work for whoever may manage.
    pub(crate) fn ask_access(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        if call.actor.kind != "person" || call.actor.via.is_some() {
            return Err(Refusal::new("people_only", "Only a person asks for access.", "Say in your answer what you couldn't read."));
        }
        let (ty, id) = self.visible(call, string_arg(args, "object")?)?;
        let field = optional_string(args, "field");
        let why = optional_string(args, "why").map(str::trim).filter(|w| !w.is_empty());
        let title = match field {
            Some(field) => format!("Access to {field}"),
            None => "Access to this record".to_string(),
        };
        let object = format!("{ty}/{id}");
        let record_level: i32 = self.rows(&format!("SELECT _level FROM {} WHERE _id = $1", table(ty)), &[&id])?[0].get(0);
        let rows = self.rows(
            "INSERT INTO sepia.work_items (object, title, origin, made_by, level, compartments, writer_level, writer_compartments)
             VALUES ($1, $2, 'person', $3, $4, '{}', 0, '{}') RETURNING id",
            &[&object, &title, &call.actor.id, &record_level],
        )?;
        let item: i64 = rows[0].get(0);
        self.event(call, item, "access_asked", why.or(Some("")))?;
        call.records.push(object.clone());
        Ok(json!({ "work": item, "object": object }))
    }
}

/// A threshold's group in words, as an item's record is shown: the group's key, or all the records it counts.
fn group_words(evidence: Option<&Value>) -> String {
    match evidence.map(|e| &e["group"]) {
        None | Some(Value::Null) if evidence.is_some_and(|e| e["threshold"]["by"].is_null()) => "All of them".to_string(),
        Some(Value::Null) | None => "With none".to_string(),
        Some(Value::String(s)) => s.replace('_', " "),
        Some(other) => other.to_string(),
    }
}

/// What a threshold's signal says, for its screen: the measure, the group, the value it's at, its line, and the set of
/// records it was worked out over, as a list's filter, so it opens in Explore. Its words came from the model and the
/// watch, read at the rule's own requirement, which the reader is cleared for.
fn group_view(evidence: &Value) -> Value {
    let threshold = &evidence["threshold"];
    let mut conditions: Vec<String> = threshold["where"].as_str().map(|w| format!("({w})")).into_iter().collect();
    if let Some(by) = threshold["by"].as_str() {
        let key = &evidence["group"];
        conditions.push(match key {
            Value::Null => format!("{by} == null"),
            key if evidence["group_is_a_record"] == true => format!("{by} == record({key})"),
            other => format!("{by} == {other}"),
        });
    }
    json!({
        "measure": threshold["measure"],
        "by": threshold["by"],
        "key": evidence["group"],
        "value": evidence["value"],
        "above": threshold["above"],
        "below": threshold["below"],
        "unit": evidence["unit"],
        "records": evidence["records"],
        "filter": conditions.join(" && "),
    })
}

/// The tools this answers, as the toolkit lists and runs them (see `crate::tools::Tool`).
pub(crate) const TOOLS: &[Tool] = &[
    Tool::listed("work", Who::Anyone, 200, work_definition, |e, c, a| e.work(c, a)),
    Tool::listed("open_work", Who::Anyone, 210, open_work_definition, |e, c, a| e.open_work(c, a)),
    Tool::listed("update_work", Who::Anyone, 220, update_work_definition, |e, c, a| e.update_work(c, a)),
    Tool::listed("hand_over", Who::Anyone, 230, hand_over_definition, |e, c, a| e.hand_over(c, a)),
    Tool::listed("close_work", Who::People, 50, close_work_definition, |e, c, a| e.close_work(c, a)),
    Tool::listed("ask_access", Who::People, 190, ask_access_definition, |e, c, a| e.ask_access(c, a)),
];

fn work_definition() -> Value {
    json!({
        "name": "work",
        "description": "Lists pieces of work: something that needs handling, owned by a person, a team or an agent until it's done. Every open flag from a rule has one. `owner` picks whose: me (yours and your teams', the default), unowned, agents, made (what you opened), all, or agent:NAME for what one agent owns or opened. `state` is open (the default), closed or all. With `object`, only work on that record. With `id`, one piece of work and its thread of notes, handovers and changes.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "id": { "type": "integer" },
                "owner": { "type": "string", "description": "me, unowned, agents, made, all, or agent:NAME." },
                "state": { "type": "string", "enum": ["open", "closed", "all"] },
                "object": { "type": "string", "description": "A record, written Type/id." },
                "limit": { "type": "integer", "description": "At most 200. Defaults to 50." }
            }
        }
    })
}

fn open_work_definition() -> Value {
    json!({
        "name": "open_work",
        "description": "Opens a piece of work on a record: something a person or an agent needs to handle, with what needs doing as its title. Give `evidence` for what you found and why, such as the path from one record to another, and it's kept with the work. Opening the same title on the same record again, while yours is open, adds a note to it instead.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "object": { "type": "string", "description": "A record, written Type/id." },
                "title": { "type": "string", "description": "What needs doing, in at most 200 characters." },
                "note": { "type": "string" },
                "evidence": { "type": "object", "description": "What you read that shows it, such as a path or the facts you cited." },
                "owner_kind": { "type": "string", "enum": ["person", "team", "agent"] },
                "owner": { "type": "string", "description": "Who should handle it. They have to be able to read the record." },
                "due_days": { "type": "number", "description": "Days from now it's due, if it's due." }
            },
            "required": ["object", "title"]
        }
    })
}

fn update_work_definition() -> Value {
    json!({
        "name": "update_work",
        "description": "Adds a note to a piece of work, or changes its state (open, in_progress, waiting) or its due date. Only on work that's yours, your team's, that you opened, or that nobody owns yet.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "id": { "type": "integer" },
                "note": { "type": "string" },
                "state": { "type": "string", "enum": ["open", "in_progress", "waiting"] },
                "due_days": { "type": "number" }
            },
            "required": ["id"]
        }
    })
}

fn hand_over_definition() -> Value {
    json!({
        "name": "hand_over",
        "description": "Gives a piece of work to a person, a team or an agent, with a note saying where it stands. They have to be able to read it.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "id": { "type": "integer" },
                "owner_kind": { "type": "string", "enum": ["person", "team", "agent"] },
                "owner": { "type": "string" },
                "note": { "type": "string" }
            },
            "required": ["id", "owner_kind", "owner"]
        }
    })
}

fn close_work_definition() -> Value {
    json!({
        "name": "close_work",
        "description": "Closes a piece of work with how it ended. `dropped` says it was left undone on purpose.",
        "inputSchema": {
            "type": "object",
            "properties": { "id": { "type": "integer" }, "outcome": { "type": "string" }, "dropped": { "type": "boolean" } },
            "required": ["id", "outcome"]
        }
    })
}

fn ask_access_definition() -> Value {
    json!({
        "name": "ask_access",
        "description": "Asks for access to a record, or to one of its values you can't read, as work for whoever may manage.",
        "inputSchema": {
            "type": "object",
            "properties": { "object": { "type": "string" }, "field": { "type": "string" }, "why": { "type": "string" } },
            "required": ["object"]
        }
    })
}
