//! What changed since a person was last on Home: the signals that opened in what they may read, the
//! choices others and agents made, and, for people whose job is data, the problems the syncs found. Home's other parts
//! come from the calls that already make them: `decisions` for what needs the person, and saved work for their lists.
//!
//! Every part reads through the guard as the person asking, with the same conditions as the calls that list each thing
//! in full, so nothing here lists or counts what they couldn't find there:
//! - a signal only as `flags` would show it, on a record they may read, from a rule whose reads they may see;
//! - a choice only on a run `proposal` would show them, or on work `work` would show them, and what its maker wrote only
//!   if they're cleared as high as the writer;
//! - data problems only for someone who may manage and whose rail shows Build, since a failed row can hold anything a
//!   source does.
//!
//! A visit is a run of opens close together, kept in `sepia.visits`. Opening Home with `visit` records it, and "since
//! last time" counts from the end of the visit before. A first visit counts back a day. When nothing changed since, the
//! reply has what did in the week before under `earlier`, read the same way, so Home has something to say.

use crate::tools::{Tool, Who};
use crate::engine::{Call, Engine, Refusal, untrusted, withheld};
use sepia_ontology::check::Need;
use postgres::types::ToSql;
use sepia_schema::table;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

/// Opens closer together than this are one visit.
const VISIT_GAP_MINUTES: i32 = 60;

/// How far back a first visit looks.
const FIRST_LOOK_HOURS: i32 = 24;

/// How far back it looks for what changed earlier, when nothing did since the last visit.
const EARLIER_DAYS: i32 = 7;

/// How many of each kind of change one reply reads at most. Past it, the reply says there are more.
const MOST_READ: i64 = 300;
/// How many changes are read from the store at a time, while those the reader may see are picked out.
const READ_PAGE: i64 = 200;

/// How many groups of each kind one reply lists, and how many records each names, and carries to open as a set.
const MOST_GROUPS: usize = 12;
const MOST_NAMED: usize = 3;
const MOST_CARRIED: usize = 100;

/// One change, before it's grouped with the others like it.
struct Change {
    /// What happened: `approved`, `declined`, `ran`, `done` or `dropped`.
    verb: &'static str,
    by: String,
    by_kind: Option<String>,
    ty: String,
    object: Option<String>,
    /// The action it ran, or the rule its work came from.
    action: Option<String>,
    at: String,
    run: Option<i64>,
    work: Option<i64>,
    /// What its maker wrote, as the reader may see it.
    said: Option<Value>,
}

impl Engine<'_> {
    /// Records that the person opened Home, and gives when the visit before this one ended, if there was one, with
    /// when this one began.
    fn visit(&mut self, call: &Call<'_>) -> Result<(Option<String>, String), Refusal> {
        let rows = self.rows(
            &format!(
                "INSERT INTO sepia.visits (actor, began, latest) VALUES ($1, now(), now())
                 ON CONFLICT (actor) DO UPDATE SET
                   previous = CASE WHEN sepia.visits.latest < now() - interval '{VISIT_GAP_MINUTES} minutes' THEN sepia.visits.latest ELSE sepia.visits.previous END,
                   began = CASE WHEN sepia.visits.latest < now() - interval '{VISIT_GAP_MINUTES} minutes' THEN now() ELSE sepia.visits.began END,
                   latest = now()
                 RETURNING previous::text, began::text"
            ),
            &[&call.actor.id],
        )?;
        Ok((rows[0].get(0), rows[0].get(1)))
    }

    /// The same, read without recording an open.
    fn last_visit(&mut self, call: &Call<'_>) -> Result<(Option<String>, String), Refusal> {
        let rows = self.rows("SELECT previous::text, began::text FROM sepia.visits WHERE actor = $1", &[&call.actor.id])?;
        match rows.first() {
            Some(row) => Ok((row.get(0), row.get(1))),
            None => Ok((None, self.rows("SELECT now()::text", &[])?[0].get(0))),
        }
    }

    /// What changed since the person was last on Home. `visit` records this open as part of a visit.
    pub(crate) fn what_changed(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        if call.actor.kind != "person" {
            return Err(Refusal::new("people_only", "What changed since last time is a person's, counted from their own visits to Home.", "Use `flags`, `proposals` and `work` to find what's new."));
        }
        let (previous, began) = if args.get("visit").and_then(Value::as_bool).unwrap_or(false) { self.visit(call)? } else { self.last_visit(call)? };
        let since: String = match &previous {
            Some(at) => at.clone(),
            None => self.rows(&format!("SELECT ($1::text::timestamptz - interval '{FIRST_LOOK_HOURS} hours')::text"), &[&began])?[0].get(0),
        };
        let (signals, signals_total, signals_more) = self.signals_since(call, &since)?;
        let (decided, decided_total, decided_more) = self.decided_since(call, &since)?;
        let mut out = json!({
            "since": since,
            "first_visit": previous.is_none(),
            "signals": { "total": signals_total, "groups": signals },
            "decided": { "total": decided_total, "groups": decided },
        });
        if signals_more {
            out["signals"]["more"] = json!(true);
        }
        if decided_more {
            out["decided"]["more"] = json!(true);
        }
        if self.data_is_their_job(call)? {
            out["data"] = self.data_since(&since)?;
        }
        if signals_total == 0 && decided_total == 0 {
            let week: String = self.rows(&format!("SELECT (now() - interval '{EARLIER_DAYS} days')::text"), &[])?[0].get(0);
            let (signals, signals_total, _) = self.signals_since(call, &week)?;
            let (decided, decided_total, _) = self.decided_since(call, &week)?;
            if signals_total + decided_total > 0 {
                out["earlier"] = json!({ "signals": { "groups": signals }, "decided": { "groups": decided } });
            }
        }
        Ok(out)
    }

    /// Whoever may manage and has Build on their rail: the people a sync's problems are for. Managing is what lets them
    /// see a failed row at all, and the rail is how their job is said.
    pub(crate) fn data_is_their_job(&mut self, call: &Call<'_>) -> Result<bool, Refusal> {
        if !crate::manager::may_manage(self, call.actor) {
            return Ok(false);
        }
        let spaces = crate::settings::spaces(self, call.actor)?;
        Ok(spaces["spaces"].as_array().is_some_and(|s| s.iter().any(|s| s == "build")))
    }

    /// The signals opened since, still open, that the person may see, grouped by type and rule, the most severe first.
    fn signals_since(&mut self, call: &mut Call<'_>, since: &String) -> Result<(Vec<Value>, i64, bool), Refusal> {
        let level = call.actor.clearance.level as i32;
        let held: Vec<String> = call.actor.clearance.compartments.iter().cloned().collect();
        let compiled = self.compiled;
        let mut groups = Vec::new();
        let (mut total, mut more) = (0i64, false);
        let with = self.types_of("SELECT DISTINCT object_type FROM sepia.flags WHERE closed_at IS NULL AND opened_at > $1::text::timestamptz", &[since])?;
        for (ty, t) in &compiled.ontology.object_types {
            if !with.contains(ty) || !self.can_read_type(call.actor, ty) {
                continue;
            }
            // The same conditions as `flags`, so nothing is counted here that the list wouldn't show.
            let (readable, hidden) = self.rule_reach(call, ty)?;
            let rows = self.rows(
                &format!(
                    "SELECT f.kind, f.rule, f.severity, count(DISTINCT r._id), max(f.opened_at)::text, array_agg(r._id ORDER BY f.opened_at DESC, f.id DESC)
                     FROM sepia.flags f
                     LEFT JOIN sepia.merges m ON m.object_type = f.object_type AND m.from_id = f.object_id
                     JOIN {target} r ON r._id = COALESCE(m.into_id, f.object_id)
                     WHERE f.closed_at IS NULL AND f.opened_at > $1::text::timestamptz AND f.object_type = $2 AND r._level <= $3 AND f.level <= $3
                       AND f.compartments <@ $4 AND (f.kind <> 'rule' OR f.rule = ANY($5)){hidden}
                     GROUP BY 1, 2, 3",
                    target = table(ty),
                ),
                &[since, ty, &level, &held, &readable],
            )?;
            for row in &rows {
                let (kind, rule, severity, count): (String, Option<String>, String, i64) = (row.get(0), row.get(1), row.get(2), row.get(3));
                // Counted by record, so two signals of one kind on the same record are one line's one record.
                let mut ids: Vec<String> = Vec::new();
                for id in row.get::<_, Vec<String>>(5) {
                    if ids.len() < MOST_CARRIED && !ids.contains(&id) {
                        ids.push(id);
                    }
                }
                total += count;
                let meaning = match rule.as_deref() {
                    Some(sepia_actions::flags::QUARANTINED) => Some(sepia_actions::flags::QUARANTINED_MEANING.to_string()),
                    Some(name) => t.rules.get(name).map(|r| r.meaning.clone()),
                    None => None,
                };
                groups.push(json!({
                    "type": ty,
                    "kind": kind,
                    "rule": rule,
                    "severity": severity,
                    "meaning": meaning,
                    "count": count,
                    "latest": row.get::<_, String>(4),
                    "ids": ids,
                }));
            }
        }
        let rank = |g: &Value| match g["severity"].as_str() {
            Some("high") => 0,
            Some("medium") => 1,
            _ => 2,
        };
        groups.sort_by(|a, b| rank(a).cmp(&rank(b)).then(b["count"].as_i64().cmp(&a["count"].as_i64())).then(b["latest"].as_str().cmp(&a["latest"].as_str())));
        if groups.len() > MOST_GROUPS {
            groups.truncate(MOST_GROUPS);
            more = true;
        }
        for group in &mut groups {
            let ty = group["type"].as_str().unwrap_or_default().to_string();
            let ids: Vec<String> = group["ids"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
            group["records"] = self.named(call, &ty, &ids)?;
            for id in &ids {
                call.records.push(format!("{ty}/{id}"));
            }
        }
        Ok((groups, total, more))
    }

    /// The types a question names, such as which have any open signal, so the rest aren't each asked for nothing. It only
    /// decides what's asked next, and is never shown.
    pub(crate) fn types_of(&mut self, question: &str, given: &[&(dyn ToSql + Sync)]) -> Result<BTreeSet<String>, Refusal> {
        Ok(self.rows(question, given)?.iter().map(|row| row.get(0)).collect())
    }

    /// The first few of these records with their titles, as the reader may read them.
    fn named(&mut self, call: &mut Call<'_>, ty: &str, ids: &[String]) -> Result<Value, Refusal> {
        let objects: Vec<String> = ids.iter().take(MOST_NAMED).map(|id| format!("{ty}/{id}")).collect();
        let titles = self.titles_by_object(call, &objects)?;
        // A record that's since been raised out of reach keeps its place but not its name.
        Ok(objects.iter().map(|object| json!({ "object": object, "title": titles.get(object) })).collect())
    }

    /// The choices others and agents made since: proposals approved or declined, actions run without needing anyone's
    /// approval, and work closed. Each only as the reader may see it, grouped by who did what, the newest first.
    fn decided_since(&mut self, call: &mut Call<'_>, since: &String) -> Result<(Vec<Value>, i64, bool), Refusal> {
        let me = call.actor.id.clone();
        let mut changes: Vec<Change> = Vec::new();
        let mut more = false;

        // Approvals and declines by someone else.
        let (mut kept, mut offset) = (0_i64, 0_i64);
        'approvals: loop {
            let rows = self.rows(
                &format!(
                    "SELECT a.run_id, a.person_id, a.decision, a.note, a.writer_level, a.writer_compartments, a.at::text, r.object_type, r.object_id, r.action, p.kind
                     FROM sepia.approvals a JOIN sepia.runs r ON r.id = a.run_id LEFT JOIN sepia.actors p ON p.id = a.person_id
                     WHERE a.at > $1::text::timestamptz AND a.person_id <> $2
                     ORDER BY a.at DESC, a.run_id DESC LIMIT {READ_PAGE} OFFSET {offset}"
                ),
                &[since, &me],
            )?;
            for row in &rows {
                let (ty, id, action): (String, Option<String>, String) = (row.get(7), row.get(8), row.get(9));
                if !self.run_visible(call, &ty, id.as_deref(), &action)? {
                    continue;
                }
                if kept == MOST_READ {
                    more = true;
                    break 'approvals;
                }
                kept += 1;
                // A record merged into another since is named by the one it's part of now.
                let id = id.map(|id| self.current_id(&ty, &id)).transpose()?;
                let writer = Need { level: row.get::<_, i32>(4).max(0) as usize, compartments: row.get::<_, Vec<String>>(5).into_iter().collect() };
                // A note can hold anything its writer could read, so it needs the writer's clearance.
                let said = row.get::<_, Option<String>>(3).map(|note| if call.actor.clearance.covers(&writer) { untrusted(json!(note)) } else { withheld() });
                changes.push(Change {
                    verb: if row.get::<_, String>(2) == "approved" { "approved" } else { "declined" },
                    by: row.get(1),
                    by_kind: row.get(10),
                    object: id.map(|id| format!("{ty}/{id}")),
                    ty,
                    action: Some(action),
                    at: row.get(6),
                    run: Some(row.get(0)),
                    work: None,
                    said,
                });
            }
            if (rows.len() as i64) < READ_PAGE {
                break;
            }
            offset += READ_PAGE;
        }

        // Actions someone else ran that needed nobody's approval: an agent working on its own, or a person. One still
        // waiting in its undo window hasn't happened yet: it's in Decisions, under "Going ahead soon".
        let (mut kept, mut offset) = (0_i64, 0_i64);
        'runs: loop {
            let rows = self.rows(
                &format!(
                    "SELECT r.id, r.actor_id, r.created_at::text, r.object_type, r.object_id, r.action, p.kind
                     FROM sepia.runs r LEFT JOIN sepia.actors p ON p.id = r.actor_id
                     WHERE r.created_at > $1::text::timestamptz AND r.actor_id <> $2 AND r.approvals_needed = 0
                       AND r.state IN ('done', 'pending', 'unknown', 'not_done')
                       AND NOT (r.state = 'pending' AND r.goes_at IS NOT NULL AND r.went_at IS NULL)
                     ORDER BY r.created_at DESC, r.id DESC LIMIT {READ_PAGE} OFFSET {offset}"
                ),
                &[since, &me],
            )?;
            for row in &rows {
                let (ty, id, action): (String, Option<String>, String) = (row.get(3), row.get(4), row.get(5));
                if !self.run_visible(call, &ty, id.as_deref(), &action)? {
                    continue;
                }
                if kept == MOST_READ {
                    more = true;
                    break 'runs;
                }
                kept += 1;
                let id = id.map(|id| self.current_id(&ty, &id)).transpose()?;
                changes.push(Change {
                    verb: "ran",
                    by: row.get(1),
                    by_kind: row.get(6),
                    object: id.map(|id| format!("{ty}/{id}")),
                    ty,
                    action: Some(action),
                    at: row.get(2),
                    run: Some(row.get(0)),
                    work: None,
                    said: None,
                });
            }
            if (rows.len() as i64) < READ_PAGE {
                break;
            }
            offset += READ_PAGE;
        }

        // Work someone else closed, as `work` would show it.
        let compiled = self.compiled;
        let with = self.types_of(
            "SELECT DISTINCT split_part(w.object, '/', 1) FROM sepia.work_events e JOIN sepia.work_items w ON w.id = e.item_id
             WHERE e.kind = 'state' AND e.text IN ('done', 'dropped') AND w.object IS NOT NULL AND e.at > $1::text::timestamptz",
            &[since],
        )?;
        for ty in compiled.ontology.object_types.keys() {
            if !with.contains(ty) || !self.can_read_type(call.actor, ty) {
                continue;
            }
            let seen = self.work_seen(call, ty)?;
            let from = self.work_from(ty);
            let rows = self.rows(
                &format!(
                    "SELECT w.id, e.actor, e.text, e.at::text, w.object, w.title, w.origin, w.writer_level, w.writer_compartments, p.kind, r._id
                     {from}
                     JOIN sepia.work_events e ON e.item_id = w.id AND e.kind = 'state' AND e.text IN ('done', 'dropped')
                     LEFT JOIN sepia.actors p ON p.id = e.actor
                     WHERE {seen} AND e.at > $1::text::timestamptz AND e.actor <> $2
                     ORDER BY e.at DESC, e.id DESC LIMIT {}",
                    MOST_READ + 1
                ),
                &[since, &me],
            )?;
            more |= rows.len() as i64 > MOST_READ;
            for row in rows.iter().take(MOST_READ as usize) {
                let (title, origin): (String, String) = (row.get(5), row.get(6));
                let (writer_level, writer_compartments): (i32, Vec<String>) = (row.get(7), row.get(8));
                let (rule, said) = if origin == "rule" {
                    (Some(title), None)
                } else if Self::sees_writing(call, writer_level, &writer_compartments) {
                    (None, Some(json!(title)))
                } else {
                    (None, Some(withheld()))
                };
                changes.push(Change {
                    verb: if row.get::<_, String>(2) == "dropped" { "dropped" } else { "done" },
                    by: row.get(1),
                    by_kind: row.get(9),
                    object: Some(format!("{ty}/{}", row.get::<_, String>(10))),
                    ty: ty.clone(),
                    action: rule,
                    at: row.get(3),
                    run: None,
                    work: Some(row.get(0)),
                    said,
                });
            }
        }

        let total = changes.len() as i64;
        // Grouped by who did what to which type, so an agent's morning of reminders is one line.
        changes.sort_by(|a, b| b.at.cmp(&a.at));
        let mut grouped: BTreeMap<(String, &'static str, String, Option<String>), Vec<Change>> = BTreeMap::new();
        let mut order = Vec::new();
        for change in changes {
            let key = (change.by.clone(), change.verb, change.ty.clone(), change.action.clone());
            if !grouped.contains_key(&key) {
                order.push(key.clone());
            }
            grouped.entry(key).or_default().push(change);
        }
        if order.len() > MOST_GROUPS {
            order.truncate(MOST_GROUPS);
            more = true;
        }
        let mut groups = Vec::new();
        for key in order {
            let changes = grouped.remove(&key).unwrap_or_default();
            let first = &changes[0];
            let ty = first.ty.clone();
            let meaning = first.action.as_deref().and_then(|name| {
                let t = self.object_type(&ty)?;
                if first.work.is_some() { t.rules.get(name).map(|r| r.meaning.clone()) } else { t.actions.get(name).map(|a| a.meaning.clone()) }
            });
            let mut ids: Vec<String> = Vec::new();
            for c in &changes {
                if let Some(id) = c.object.as_deref().and_then(|o| o.split_once('/')).map(|(_, id)| id.to_string())
                    && !ids.contains(&id)
                    && ids.len() < MOST_CARRIED
                {
                    ids.push(id);
                }
            }
            let mut group = json!({
                "verb": first.verb,
                "by": { "name": first.by, "kind": first.by_kind },
                "type": ty,
                "count": changes.len(),
                "latest": first.at,
                "ids": ids,
                "records": self.named(call, &ty, &ids)?,
            });
            if let Some(action) = &first.action {
                group[if first.work.is_some() { "rule" } else { "action" }] = json!(action);
                group["meaning"] = json!(meaning);
            }
            // One change opens on its own, and says what its maker wrote.
            if changes.len() == 1 {
                if let Some(run) = first.run {
                    group["run"] = json!(run);
                }
                if let Some(work) = first.work {
                    group["work"] = json!(work);
                }
                if let Some(said) = &first.said {
                    group["said"] = said.clone();
                }
            }
            for id in &ids {
                call.records.push(format!("{ty}/{id}"));
            }
            groups.push(group);
        }
        Ok((groups, total, more))
    }

    /// What the syncs found since: the sources that failed, the rows that went into quarantine, and when the last sync
    /// ran. Only ever for someone whose job is data, who may see every failed row anyway.
    fn data_since(&mut self, since: &String) -> Result<Value, Refusal> {
        let last_synced: Option<String> = self.rows(crate::health::LAST_READ, &[])?[0].get(0);
        let failed: Vec<Value> = self
            .rows("SELECT source, last_tried::text FROM sepia.source_syncs WHERE problems IS NOT NULL AND last_tried > $1::text::timestamptz ORDER BY source", &[since])?
            .iter()
            .map(|r| json!({ "source": r.get::<_, String>(0), "at": r.get::<_, String>(1) }))
            .collect();
        let failed_runs: i64 = self
            .rows("SELECT count(*) FROM sepia.pipeline_runs WHERE kind = 'sync' AND ok = false AND finished_at > $1::text::timestamptz", &[since])?[0]
            .get(0);
        let types: Vec<Value> = self
            .rows(
                "SELECT q.object_type, count(*), count(*) FILTER (WHERE s.started_at > $1::text::timestamptz)
                 FROM sepia.quarantine q JOIN sepia.syncs s ON s.id = q.first_sync
                 WHERE q.resolved_sync IS NULL GROUP BY 1 ORDER BY 3 DESC, 2 DESC, 1",
                &[since],
            )?
            .iter()
            .map(|r| json!({ "type": r.get::<_, String>(0), "waiting": r.get::<_, i64>(1), "new": r.get::<_, i64>(2) }))
            .collect();
        let waiting: i64 = types.iter().filter_map(|t| t["waiting"].as_i64()).sum();
        let new: i64 = types.iter().filter_map(|t| t["new"].as_i64()).sum();
        Ok(json!({
            "last_synced": last_synced,
            "failed": failed,
            "failed_syncs": failed_runs,
            "quarantine": { "waiting": waiting, "new": new, "types": types },
        }))
    }

    /// How the person calling has arranged Home: its tiles in order, each with its size (`s`, `m`, `l`, or `off` for one
    /// taken away), or null for Sepia's own arrangement. Given `tiles`, it's kept; an empty list goes back to Sepia's.
    /// It names tiles only, never what's in them: each tile reads its own, through the guard.
    fn home_layout(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        if call.actor.kind != "person" || call.actor.via.is_some() {
            return Err(Refusal::new("people_only", "Only a person arranges their own Home.", "Arrange it on Home, signed in as yourself."));
        }
        let person = call.actor.id.clone();
        if let Some(tiles) = args.get("tiles") {
            let bad = || Refusal::new("bad_layout", format!("`tiles` is a list of at most {MOST_TILES} tiles, each once, as {{\"id\", \"size\"}}, with a size of s, m, l or off."), "Move or resize the tile on Home again.");
            let tiles = tiles.as_array().filter(|t| t.len() <= MOST_TILES).ok_or_else(bad)?;
            let mut kept: Vec<Value> = Vec::new();
            for tile in tiles {
                let id = tile["id"].as_str().filter(|id| tile_id(id) && !kept.iter().any(|k| k["id"] == **id)).ok_or_else(bad)?;
                let size = tile["size"].as_str().filter(|s| ["s", "m", "l", "off"].contains(s)).ok_or_else(bad)?;
                kept.push(json!({ "id": id, "size": size }));
            }
            if kept.is_empty() {
                self.rows("DELETE FROM sepia.home_layouts WHERE person = $1", &[&person])?;
            } else {
                self.rows(
                    "INSERT INTO sepia.home_layouts (person, tiles) VALUES ($1, $2)
                     ON CONFLICT (person) DO UPDATE SET tiles = EXCLUDED.tiles, set_at = now()",
                    &[&person, &json!(kept)],
                )?;
            }
        }
        let tiles: Option<Value> = self.rows("SELECT tiles FROM sepia.home_layouts WHERE person = $1", &[&person])?.first().map(|r| r.get(0));
        Ok(json!({ "tiles": tiles }))
    }
}

/// The most tiles a Home layout holds.
const MOST_TILES: usize = 80;

/// A tile's id as Home gives it: a word such as `needs`, or one with a chart's number, such as `chart:12`.
fn tile_id(id: &str) -> bool {
    let (word, number) = id.split_once(':').unwrap_or((id, "0"));
    (1..=20).contains(&word.len()) && word.bytes().all(|b| b.is_ascii_lowercase()) && (1..=19).contains(&number.len()) && number.bytes().all(|b| b.is_ascii_digit())
}

/// The tools this answers, as the toolkit lists and runs them (see `crate::tools::Tool`).
pub(crate) const TOOLS: &[Tool] = &[
    Tool::listed("what_changed", Who::People, 170, what_changed_definition, |e, c, a| e.what_changed(c, a)),
    Tool::unlisted("home_layout", |e, c, a| e.home_layout(c, a)),
];

fn what_changed_definition() -> Value {
    json!({
        "name": "what_changed",
        "description": "Says what changed since you were last on Home: the signals that opened on records you may read, the choices others and agents made (proposals approved or declined, actions run without needing approval, work closed), and, if data is your job, what the syncs found. Each is grouped, with how many and the first few records. `visit` records this as a visit to Home; a first visit looks back a day.",
        "inputSchema": { "type": "object", "properties": { "visit": { "type": "boolean" } } }
    })
}
