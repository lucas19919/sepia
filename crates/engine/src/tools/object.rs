//! The semantic object: one record as the ontology defines it, in the same parts for every type, read in one call
//! through the guard at the reader's clearance. It's what an agent reads, and what a person's dossier is built from,
//! so both always see the same thing.
//!
//! Nothing in it is presentation. Each part, and each item in a part, has an id an agent can cite, written
//! `Type/id#part` or `Type/id#part.item`. A value, link, measure or action the model hides from the reader isn't named,
//! only counted in its part's `withheld`, because that's a fact about the model, not the data. Nothing about hidden
//! data is counted at all: a link counts only the records the reader can read, and a hidden record, signal, event or
//! change to a hidden value leaves no trace, so nothing in the object moves when only hidden data does.
//!
//! It can also be read as it stood at a time, `as_of`, for an audit or a dispute. Values are rebuilt from the history,
//! signals are those open then, and links from the history where it holds them. Measures and actions are worked out
//! on today's data, and say so, as does a link the history doesn't hold. Clearance is always today's: what the reader
//! can't read now stays hidden however it stood then, a record raised since stays hidden, and a time the record was
//! above the reader reads the same as a time before it existed. What changed while the record was above the reader
//! leaves no trace, in the past or today.

use super::*;
use sepia_ontology::check::Need;
use sepia_schema::columns_of;
use std::collections::HashMap;

/// The parts, in the order the ontology gives them. Identity always comes back, because everything else hangs on it.
pub const PARTS: [&str; 7] = ["identity", "values", "links", "measures", "signals", "history", "actions"];

/// How many pages of runs, notes or comments a record's history reads past those the reader can't see before it stops
/// and says there may be more.
const HIDDEN_PAGES: usize = 10;

/// How many records each link lists before it's only counted, unless asked for another number, and at most.
const FIRST_PER_LINK: i64 = 5;
const MOST_PER_LINK: i64 = 25;
/// How many events the history holds, newest first, unless asked for another number, and at most.
const HISTORY_EVENTS: usize = 50;
const MOST_HISTORY_EVENTS: usize = 200;
/// How many lines of a record's history are read at a time, while those the reader may read are picked out.
const HISTORY_PAGE: usize = 200;
/// How many records of each link the history looks at for their signals and actions.
const LINKED_IN_HISTORY: i64 = 200;
/// How many past signals the signals part lists.
const PAST_SIGNALS: i64 = 50;

/// One part's id, or one item's in a part.
pub fn part_id(object: &str, part: &str) -> String {
    format!("{object}#{part}")
}

fn item_id(object: &str, part: &str, item: &str) -> String {
    format!("{object}#{part}.{item}")
}

/// Where a value came from: its system, and the table and column the binding read it from.
struct Origin {
    system: String,
    table: Option<String>,
    column: Option<String>,
    worked_out: bool,
}

/// One event in a record's history, with the time it sorts by.
struct Event {
    at: String,
    value: Value,
}

/// When a history row happened, in SQL.
pub(super) const HAPPENED: &str = "COALESCE(h.at, s.started_at)";

/// A time in SQL as microseconds since 1970, which compare exactly.
fn micros(time: &str) -> String {
    format!("(extract(epoch FROM {time}) * 1000000)::bigint")
}

/// A time a record is read as of, as the store writes it, and in microseconds.
pub(super) struct Then {
    at: String,
    micros: i64,
}

impl Then {
    fn sql(&self) -> String {
        format!("{}::timestamptz", text(&self.at))
    }
}

/// When a record's level changed, from the `_level` rows the sync and actions write into its history.
pub(crate) struct Levels {
    /// Each change in order: when, in microseconds and as the store writes it, and the level before and after.
    changes: Vec<(i64, String, i32, i32)>,
    now: i32,
}

impl Levels {
    /// Its level after anything that happened at `t`.
    fn at(&self, t: i64) -> i32 {
        match self.changes.iter().rev().find(|c| c.0 <= t) {
            Some(c) => c.3,
            None => self.changes.first().map_or(self.now, |c| c.2),
        }
    }

    /// Its level just before `t`.
    fn before(&self, t: i64) -> i32 {
        match self.changes.iter().rev().find(|c| c.0 < t) {
            Some(c) => c.3,
            None => self.changes.iter().find(|c| c.0 >= t).map_or(self.now, |c| c.2),
        }
    }

    /// Whether something that happened at `t` was within `level`: the record was, both before and after.
    pub(crate) fn readable(&self, t: i64, level: i32) -> bool {
        self.before(t) <= level && self.at(t) <= level
    }

    /// When something that happened at `t` could first be seen at `level`: then, or when the record next came back
    /// within it. None if it never has.
    fn seen_from(&self, t: i64, at: &str, level: i32) -> Option<String> {
        if self.readable(t, level) {
            return Some(at.to_string());
        }
        self.changes.iter().find(|c| c.0 >= t && c.2 > level && c.3 <= level).map(|c| c.1.clone())
    }
}

/// What a read is as of, if anything, and the record's levels over time, which every part uses.
struct When<'w> {
    then: Option<&'w Then>,
    levels: &'w Levels,
}

impl When<'_> {
    /// A condition that `time` is no later than the time read as of. Nothing when reading today.
    fn upto(&self, time: &str) -> String {
        self.then.map(|t| format!(" AND {time} <= {}", t.sql())).unwrap_or_default()
    }
}

/// The same refusal for a time the record didn't exist and a time it was above the reader, so one can't be told from
/// the other.
fn not_then(object: &str, at: &str) -> Refusal {
    Refusal::new("not_then", format!("There's nothing on {object} you can read as of {at}."), "Pick a later time, or leave `as_of` out to read it as it is now.")
}

/// A record's level at a time, in SQL, worked out from its history the way `Levels` does.
fn level_then(ty: &str, id: &str, now: &str, then: &Then) -> String {
    let rows = format!("FROM sepia.history h LEFT JOIN sepia.syncs s ON s.id = h.sync_id WHERE h.object_type = {} AND h.object_id = {id} AND h.property = '_level'", text(ty));
    format!(
        "COALESCE((SELECT (h.new_value)::int {rows} AND {HAPPENED} <= {t} ORDER BY {HAPPENED} DESC, h.id DESC LIMIT 1), (SELECT (h.old_value)::int {rows} AND {HAPPENED} > {t} ORDER BY {HAPPENED}, h.id LIMIT 1), {now})",
        t = then.sql(),
    )
}

impl<'a> Engine<'a> {
    pub(super) fn read_object(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        let (ty, id) = self.visible(call, string_arg(args, "object")?)?;
        let ty = ty.to_string();
        let object = format!("{ty}/{id}");
        let wanted = wanted_parts(args)?;
        let first = args.get("first").and_then(Value::as_i64).unwrap_or(FIRST_PER_LINK).clamp(0, MOST_PER_LINK);
        let events = args.get("history").and_then(Value::as_u64).map(|n| n as usize).unwrap_or(HISTORY_EVENTS).clamp(1, MOST_HISTORY_EVENTS);
        let then = self.then(args)?;
        let levels = self.levels(&ty, &id)?;
        if let Some(then) = &then {
            self.readable_then(call, &ty, &id, &object, then, &levels)?;
        }
        call.records.push(object.clone());
        let when = When { then: then.as_ref(), levels: &levels };

        let mut out = json!({ "object": object, "model_version": self.compiled.version });
        if let Some(then) = &then {
            out["as_of"] = json!(then.at);
        }
        out["identity"] = self.identity_part(call, &ty, &id, &object, &when)?;
        if self.lake_of(&ty, &id).is_some() {
            out["identity"]["can_download"] = json!(true);
        }
        for part in &wanted {
            let mut value = match part.as_str() {
                "values" => self.values_part(call, &ty, &id, &object, &when)?,
                "links" => self.links_part(call, &ty, &id, &object, first, &when)?,
                "measures" => self.measures_part(call, &ty, &id, &object)?,
                "signals" => self.signals_part(call, &ty, &id, &object, &when)?,
                "history" => self.history_part(call, &ty, &id, &object, events, &when)?,
                "actions" => self.actions_part(call, &ty, &id, &object)?,
                _ => continue,
            };
            // Measures and actions are worked out on today's data, and a past read says so.
            if then.is_some() && matches!(part.as_str(), "measures" | "actions") {
                value["shows"] = json!("today");
            }
            out[part.as_str()] = value;
        }
        Ok(out)
    }

    /// The time a read is as of, checked: one the store can read, and not later than now.
    fn then(&mut self, args: &Value) -> Result<Option<Then>, Refusal> {
        let Some(given) = args.get("as_of").filter(|v| !v.is_null()) else { return Ok(None) };
        let fix = "Give a time such as 2026-11-17 or 2026-11-17T09:30:00Z, or leave `as_of` out to read the record as it is now.";
        let given = given.as_str().ok_or_else(|| Refusal::new("bad_as_of", "`as_of` is a date or a time, written as text.", fix))?;
        let row = self
            .client
            .query_one(&format!("SELECT ($1::text)::timestamptz::text, {}, ($1::text)::timestamptz > now()", micros("($1::text)::timestamptz")), &[&given])
            .map_err(|_| Refusal::new("bad_as_of", "`as_of` isn't a date or time Sepia can read.", fix))?;
        if row.get::<_, bool>(2) {
            return Err(Refusal::new("as_of_ahead", "`as_of` is later than now, and a record can only be read as it was.", "Give a time that's passed, or leave `as_of` out to read it as it is now."));
        }
        Ok(Some(Then { at: row.get(0), micros: row.get(1) }))
    }

    /// When the record's level changed, and what it is now.
    pub(crate) fn levels(&mut self, ty: &str, id: &str) -> Result<Levels, Refusal> {
        let rows = self.rows(
            &format!(
                "SELECT {}, {HAPPENED}::text, (h.old_value)::int, (h.new_value)::int FROM sepia.history h LEFT JOIN sepia.syncs s ON s.id = h.sync_id
                 WHERE h.object_type = $1 AND h.object_id = $2 AND h.property = '_level' ORDER BY 1, h.id",
                micros(HAPPENED),
            ),
            &[&ty, &id],
        )?;
        let changes = rows.iter().map(|r| (r.get(0), r.get(1), r.get::<_, Option<i32>>(2).unwrap_or(0), r.get::<_, Option<i32>>(3).unwrap_or(0))).collect();
        let now = self.rows(&format!("SELECT _level FROM {} WHERE _id = $1", table(ty)), &[&id])?.first().map_or(0, |r| r.get(0));
        Ok(Levels { changes, now })
    }

    /// Refuses a time the record didn't exist yet, or was above the reader, in the same words.
    fn readable_then(&mut self, call: &Call<'_>, ty: &str, id: &str, object: &str, then: &Then, levels: &Levels) -> Result<(), Refusal> {
        let first = self.rows(
            &format!(
                "SELECT min({}) FROM sepia.history h LEFT JOIN sepia.syncs s ON s.id = h.sync_id WHERE h.object_type = $1 AND h.object_id = $2 AND h.property <> '_level'",
                micros(HAPPENED),
            ),
            &[&ty, &id],
        )?;
        let born: Option<i64> = first.first().and_then(|r| r.get(0));
        if born.is_none_or(|b| b > then.micros) || levels.at(then.micros) > call.actor.clearance.level as i32 {
            return Err(not_then(object, &then.at));
        }
        Ok(())
    }

    /// The record's row as it stood at a time: each property's last value in the history by then, and empty where
    /// there's none, because it hadn't been read yet. Everything else is today's.
    fn past_row(&self, ty: &str, then: &Then) -> String {
        let t = self.object_type(ty).expect("visible checked");
        let mut values = vec!["jsonb_build_object('_source_missing', COALESCE(last.v -> 'source_missing', 'false'::jsonb))".to_string()];
        for (name, p) in &t.properties {
            let columns = columns_of(name, p);
            values.push(if p.ty == "money" {
                format!("jsonb_build_object({}, last.v -> {n} -> 'amount', {}, last.v -> {n} -> 'currency')", text(&columns[0].0), text(&columns[1].0), n = text(name))
            } else {
                format!("jsonb_build_object({}, last.v -> {})", text(&columns[0].0), text(name))
            });
        }
        format!(
            "SELECT (jsonb_populate_record(NULL::{target}, to_jsonb(t) || {values})).* FROM {target} t,
             LATERAL (SELECT COALESCE(jsonb_object_agg(x.property, x.new_value), '{{}}'::jsonb) AS v FROM (
                 SELECT DISTINCT ON (h.property) h.property, h.new_value FROM sepia.history h LEFT JOIN sepia.syncs s ON s.id = h.sync_id
                 WHERE h.object_type = {ty_text} AND h.object_id = t._id AND h.property NOT LIKE 'link:%' AND h.property <> '_level' AND {HAPPENED} <= {at}
                 ORDER BY h.property, {HAPPENED} DESC, h.id DESC) x) last
             WHERE t._id = $1",
            target = table(ty),
            values = values.join(" || "),
            ty_text = text(ty),
            at = then.sql(),
        )
    }

    /// Like `select_one`, on the record as it stood at a time. The caller has checked it was readable then.
    fn select_then(&mut self, call: &mut Call<'_>, ty: &str, id: &str, object: &str, columns: &[Column], when: &When<'_>) -> Result<Map<String, Value>, Refusal> {
        let Some(then) = when.then else { return self.select_one(call, ty, id, object, columns) };
        let select = Self::select_list(columns);
        if select.is_empty() {
            return Self::read_nothing(call, object, columns);
        }
        let sql = format!("SELECT {} FROM ({}) r", select.join(", "), self.past_row(ty, then));
        let rows = self.rows(&sql, &[&id])?;
        let row = rows.first().ok_or_else(Refusal::not_found)?;
        Self::read_columns(call, object, columns, row, 0)
    }

    pub(super) fn readable_member(&self, call: &Call<'_>, ty: &str, name: &str) -> bool {
        call.actor.clearance.covers(&self.checker.member_need(ty, name))
    }

    /// Its address, type and meaning, its title, its key values and its state.
    fn identity_part(&mut self, call: &mut Call<'_>, ty: &str, id: &str, object: &str, when: &When<'_>) -> Result<Value, Refusal> {
        let t = self.object_type(ty).expect("visible checked");
        let mut columns = vec![self.column(call, ty, "r", "title", &t.title, true)?];
        let mut withheld_keys = 0;
        let mut keys = Vec::new();
        for name in &t.key_properties {
            if !self.readable_member(call, ty, name) {
                withheld_keys += 1;
                continue;
            }
            keys.push(name.clone());
            columns.push(self.field(call, ty, name)?);
        }
        let mut values = self.select_then(call, ty, id, object, &columns, when)?;
        let title = values.remove("title").unwrap_or(Value::Null);
        let mut key_values = Map::new();
        for name in keys {
            key_values.insert(name.clone(), values.remove(&name).unwrap_or(Value::Null));
        }
        let state = match when.then {
            None => self.rows(&format!("SELECT _source_missing, _quarantined FROM {} WHERE _id = $1", table(ty)), &[&id])?,
            // Gone from its source by its history, and quarantined by when its quarantine began and ended.
            Some(then) => self.rows(
                &format!(
                    "SELECT COALESCE((SELECT h.new_value = 'true'::jsonb FROM sepia.history h LEFT JOIN sepia.syncs s ON s.id = h.sync_id
                                      WHERE h.object_type = $1 AND h.object_id = $2 AND h.property = 'source_missing' AND {HAPPENED} <= {at}
                                      ORDER BY {HAPPENED} DESC, h.id DESC LIMIT 1), false),
                            EXISTS (SELECT 1 FROM sepia.quarantine q JOIN sepia.syncs a ON a.id = q.first_sync LEFT JOIN sepia.syncs b ON b.id = q.resolved_sync
                                    WHERE q.object_type = $1 AND q.object_id = $2 AND a.started_at <= {at} AND (b.id IS NULL OR b.started_at > {at}))",
                    at = then.sql(),
                ),
                &[&ty, &id],
            )?,
        };
        let (missing, quarantined): (bool, bool) = state.first().map(|r| (r.get(0), r.get(1))).unwrap_or((false, false));
        let mut out = json!({
            "part": part_id(object, "identity"),
            "object": object,
            "type": ty,
            "meaning": t.meaning,
            "title": title,
            "key_values": key_values,
            "state": { "source_missing": missing, "quarantined": quarantined },
        });
        if withheld_keys > 0 {
            out["key_values_withheld"] = json!(withheld_keys);
        }
        // A person erased under the GDPR: their values are gone as of any date, so the dossier says Erased where
        // they were, and when. Anyone who may read the record may know that much.
        if let Some((properties, at)) = self.erased_of(ty, id)? {
            out["erased"] = json!({ "at": at, "title": properties.contains(&t.title) && out["title"].is_null() });
        }
        // The records merged into this one, with when, and who if a person merged them. Today, a person may undo one.
        let mut merges = self.merges_into(call, ty, id, &when.upto("COALESCE(m.merged_at, s.started_at)"))?;
        if !merges.is_empty() {
            out["merged_from"] = json!(merges.iter().map(|m| m["object"].clone()).collect::<Vec<_>>());
            if when.then.is_some() {
                for m in &mut merges {
                    if let Some(o) = m.as_object_mut() {
                        o.remove("can_undo");
                    }
                }
            }
            out["merges"] = json!(merges);
        }
        // The records a person confirmed this one is about, across types, with who and why. Only today's.
        if when.then.is_none() {
            let names = self.other_names(call, ty, id)?;
            if !names.is_empty() {
                out["other_names"] = json!(names);
            }
            let matched = self.confirmed_matches(call, ty, id)?;
            if !matched.is_empty() {
                out["confirmed_matches"] = json!(matched);
            }
        }
        Ok(out)
    }

    /// The system, table and column a binding reads a property from, for a record that came from `system`.
    fn origin(&self, ty: &str, system: &str, property: &str) -> Origin {
        let mut origin = Origin { system: system.to_string(), table: None, column: None, worked_out: false };
        let Some(bindings) = self.compiled.bindings.as_ref() else { return origin };
        // A binding over several sources holds a value from the source its column names, or from the joined row.
        let binding = bindings.bindings.iter().find(|b| {
            let Some(column) = b.object_type.eq(ty).then(|| b.columns.get(property)).flatten() else { return false };
            if b.joins_sources() {
                return column.source.as_deref().map_or(b.record_source() == system, |s| s == system);
            }
            b.read_sources().iter().any(|s| s == system)
        });
        let Some(binding) = binding else { return origin };
        // A binding names its table as `source.schema.table`. One with a query of its own has no single table.
        origin.table = binding.from.as_deref().map(|f| f.split_once('.').map_or(f, |(_, rest)| rest).to_string());
        let column = &binding.columns[property];
        match (&column.from, &column.sql) {
            (Some(from), None) => origin.column = Some(from.clone()),
            _ => origin.worked_out = true,
        }
        origin
    }

    /// Each property the reader may read, typed, with the source row it came from, when it last changed, and for a
    /// record merged from several systems, what each system holds and which one won.
    fn values_part(&mut self, call: &mut Call<'_>, ty: &str, id: &str, object: &str, when: &When<'_>) -> Result<Value, Refusal> {
        let t = self.object_type(ty).expect("visible checked");
        let mut names = Vec::new();
        let mut columns = Vec::new();
        let mut withheld_count = 0;
        for name in t.properties.keys() {
            if !self.readable_member(call, ty, name) {
                withheld_count += 1;
                continue;
            }
            names.push(name.clone());
            columns.push(self.column(call, ty, "r", name, name, true)?);
        }
        let values = self.select_then(call, ty, id, object, &columns, when)?;
        let stored =self.rows(&format!("SELECT r._source, r._sources, to_jsonb(r) -> '_offered' FROM {} r WHERE r._id = $1", table(ty)), &[&id])?;
        let (source, sources, offered): (Option<String>, Option<Value>, Option<Value>) =
            stored.first().map(|r| (r.get(0), r.get(1), r.get(2))).unwrap_or((None, None, None));
        let mut ids: Vec<String> = self.rows("SELECT from_id FROM sepia.merges WHERE object_type = $1 AND into_id = $2", &[&ty, &id])?.iter().map(|r| r.get(0)).collect();
        ids.push(id.to_string());
        let changes = self.rows(
            &format!(
                "SELECT h.property, {HAPPENED}::text, {}, h.source FROM sepia.history h LEFT JOIN sepia.syncs s ON s.id = h.sync_id
                 WHERE h.object_type = $1 AND h.object_id = ANY($2) AND h.property = ANY($3){} ORDER BY 3, h.id",
                micros(HAPPENED),
                when.upto(HAPPENED),
            ),
            &[&ty, &ids, &names],
        )?;
        // Each value's last change, how many it's had, and the system the last came from. A change made while the
        // record was above the reader shows as made when they could first see it, so it leaves no trace of when it was.
        let level = call.actor.clearance.level as i32;
        let mut changed: HashMap<String, (Option<String>, i64, Option<String>)> = HashMap::new();
        for row in &changes {
            let (name, at, t, from): (String, String, i64, Option<String>) = (row.get(0), row.get(1), row.get(2), row.get(3));
            let entry = changed.entry(name).or_insert((None, 0, None));
            entry.0 = when.levels.seen_from(t, &at, level);
            entry.1 += 1;
            entry.2 = from;
        }

        let erased = self.erased_of(ty, id)?.map(|(properties, _)| properties).unwrap_or_default();
        // The passage each value was read from in a document, or a value read there waiting to be confirmed. Only
        // today's: a past read doesn't say.
        let mut quoted = if when.then.is_none() { self.quoted_values(call, ty, id, &values)? } else { Default::default() };
        // What a document says of it that the record doesn't, today's too.
        let mut said = if when.then.is_none() { self.said_of_values(call, ty, id)? } else { Default::default() };
        let mut items = Vec::new();
        for (name, column) in names.iter().zip(&columns) {
            let p = &t.properties[name];
            let value = values.get(name).cloned().unwrap_or(Value::Null);
            let mut item = json!({ "part": item_id(object, "values", name), "name": name, "type": p.ty, "meaning": p.meaning, "value": value });
            if p.personal {
                item["personal"] = json!(true);
            }
            if value.is_null() && erased.contains(name) {
                item["erased"] = json!(true);
            }
            if let Some(unit) = &p.unit {
                item["unit"] = json!(unit);
            }
            if value.get("withheld").is_some() {
                items.push(item);
                continue;
            }
            // The record a value came from: the one a merge took it from, or the record's only source.
            // As it stood at a time, the system is the one its last change by then came from.
            let then_from = changed.get(name).and_then(|c| c.2.clone()).filter(|_| when.then.is_some());
            let record = sources.as_ref().and_then(|s| s.get(name)).and_then(Value::as_str).map(str::to_string).or_else(|| source.as_ref().map(|_| id.to_string()));
            if let Some(record) = &record {
                let system = then_from.clone().or_else(|| record.split_once(':').map(|(s, _)| s.to_string())).or_else(|| source.clone()).unwrap_or_default();
                let origin = self.origin(ty, &system, name);
                let mut from = json!({ "system": origin.system, "row": record });
                if let Some(table) = origin.table {
                    from["table"] = json!(table);
                }
                if let Some(column) = origin.column {
                    from["column"] = json!(column);
                }
                if origin.worked_out {
                    from["worked_out"] = json!(true);
                }
                item["source"] = from;
            }
            if let Some((at, count, _)) = changed.get(name) {
                if let Some(at) = at {
                    item["changed_at"] = json!(at);
                }
                item["first_read"] = json!(*count <= 1);
            }
            // What each system holds, when more than one does. The history keeps only the value used, so a past read
            // doesn't say.
            if let Some(Value::Object(by_record)) = offered.as_ref().filter(|_| when.then.is_none()).and_then(|o| o.get(name))
                && by_record.len() > 1
            {
                let mut offers = Vec::new();
                for (from_record, held) in by_record {
                    let system = from_record.split_once(':').map_or(from_record.as_str(), |(s, _)| s).to_string();
                    let held = if column.untrusted { untrusted(held.clone()) } else { held.clone() };
                    offers.push(json!({ "system": system, "row": from_record, "value": held, "won": record.as_deref() == Some(from_record.as_str()) }));
                }
                item["by_source"] = json!(offers);
            }
            if let Some(read) = quoted.remove(name) {
                item["read_from"] = read;
            }
            if let Some(said) = said.remove(name) {
                item["document_says"] = said;
            }
            items.push(item);
        }
        let mut out = json!({ "part": part_id(object, "values"), "values": items });
        if withheld_count > 0 {
            out["withheld"] = json!(withheld_count);
        }
        Ok(out)
    }

    /// Each link, as handles to the records it leads to, with how many there are. Records the reader can't see are
    /// counted as withheld, and a link they can't read at all is only counted.
    fn links_part(&mut self, call: &mut Call<'_>, ty: &str, id: &str, object: &str, first: i64, when: &When<'_>) -> Result<Value, Refusal> {
        let mut links = Vec::new();
        let mut withheld_links = 0;
        let level = call.actor.clearance.level;
        // The links this record's history holds, which a past read can rebuild. Others show as they are today.
        let held: Vec<String> = match when.then {
            None => Vec::new(),
            Some(_) => self
                .rows("SELECT DISTINCT substr(property, 6) FROM sepia.history WHERE object_type = $1 AND object_id = $2 AND property LIKE 'link:%'", &[&ty, &id])?
                .iter()
                .map(|r| r.get(0))
                .collect(),
        };
        for name in self.checker.member_names(ty) {
            let (target, one) = match self.checker.member(ty, &name) {
                Mem::One(target) => (target, true),
                Mem::Many(target) => (target, false),
                _ => continue,
            };
            if target == "Document" {
                continue;
            }
            if !self.readable_member(call, ty, &name) || !self.can_read_type(call.actor, &target) {
                withheld_links += 1;
                continue;
            }
            let meaning = self.link_meaning(ty, &name);
            let rebuilt = when.then.filter(|_| self.object_type(ty).is_some_and(|t| t.links.contains_key(&name)) && held.contains(&name));
            let (ids, then_level) = match rebuilt {
                // What it led to then: each record's last change in this link by then was being added. Each has to
                // have been within the reader's clearance then, as well as now.
                Some(then) => (
                    format!(
                        "SELECT x.to_id FROM (SELECT DISTINCT ON (COALESCE(h.new_value, h.old_value)) COALESCE(h.new_value, h.old_value) #>> '{{}}' AS to_id, h.new_value IS NOT NULL AS present
                         FROM sepia.history h LEFT JOIN sepia.syncs s ON s.id = h.sync_id
                         WHERE h.object_type = {ty_text} AND h.object_id = {id_text} AND h.property = {property} AND {HAPPENED} <= {at}
                         ORDER BY COALESCE(h.new_value, h.old_value), {HAPPENED} DESC, h.id DESC) x WHERE x.present",
                        ty_text = text(ty),
                        id_text = text(id),
                        property = text(&format!("link:{name}")),
                        at = then.sql(),
                    ),
                    format!(" AND {} <= {level}", level_then(&target, "r._id", "r._level", then)),
                ),
                None => {
                    let translator = Translator::new(&self.compiled.ontology, Mode::Guarded(level), None, &self.next);
                    (translator.link_ids(ty, &name, &text(id)).map_err(cant_translate)?.1, String::new())
                }
            };
            // Only what the reader can read is counted, so a hidden record linked here leaves no trace.
            let counted = self.rows(&format!("SELECT count(*) FROM {} r WHERE r._id IN ({ids}) AND r._level <= {level}{then_level}", table(&target)), &[])?;
            let count: i64 = counted[0].get(0);
            let target_type = self.object_type(&target).expect("links point at known types");
            let title_column = self.column(call, &target, "r", "title", &target_type.title, true)?;
            let select: String = Self::select_list(std::slice::from_ref(&title_column)).into_iter().map(|c| format!(", {c}")).collect();
            let rows = self.rows(&format!("SELECT r._id{select} FROM {} r WHERE r._id IN ({ids}) AND r._level <= {level}{then_level} ORDER BY r._id LIMIT {first}", table(&target)), &[])?;
            let mut shown = Vec::new();
            for row in &rows {
                let found = format!("{target}/{}", row.get::<_, String>(0));
                let mut values = Self::read_columns(call, &found, std::slice::from_ref(&title_column), row, 1)?;
                call.records.push(found.clone());
                shown.push(json!({ "object": found, "title": values.remove("title").unwrap_or(Value::Null) }));
            }
            if when.then.is_none() {
                self.link_origins(ty, id, &name, &target, &mut shown)?;
            }
            let mut entry = json!({
                "part": item_id(object, "links", &name),
                "link": name,
                "to": target,
                "cardinality": if one { "one" } else { "many" },
                "meaning": meaning,
                "count": count,
                "first": shown,
                "follow": { "tool": "linked", "args": { "object": object, "link": name } },
            });
            // A past read says which links it could rebuild. Their records are named as they're called today.
            if when.then.is_some() {
                entry["shows"] = json!(if rebuilt.is_some() { "then" } else { "today" });
            }
            links.push(entry);
        }
        let mut out = json!({ "part": part_id(object, "links"), "links": links });
        if withheld_links > 0 {
            out["withheld"] = json!(withheld_links);
        }
        Ok(out)
    }

    /// Says of each record a link leads to where the link came from, and since when it's been there, from its last change
    /// in the history. One that was there when its record was first read doesn't say since when, because that's only when
    /// Sepia first saw it. Nor does one where either record's level has moved, because it may have come while that was
    /// above the reader.
    fn link_origins(&mut self, ty: &str, id: &str, name: &str, target: &str, shown: &mut [Value]) -> Result<(), Refusal> {
        let ontology = &self.compiled.ontology;
        let ids: Vec<String> = shown.iter().filter_map(|s| s["object"].as_str()?.split_once('/').map(|(_, id)| id.to_string())).collect();
        let forward = ontology.object_types[ty].links.contains_key(name);
        // The history is on the record that declares the link.
        let declared = if forward { Some(name.to_string()) } else { ontology.object_types[target].links.iter().find(|(_, l)| l.to == ty && l.inverse == name).map(|(n, _)| n.clone()) };
        let Some(declared) = declared.filter(|_| !ids.is_empty()) else { return Ok(()) };
        let (owner, far, wheres) = if forward {
            (ty, "h.new_value #>> '{}'", "h.object_id = $2 AND h.new_value #>> '{}' = ANY($3)")
        } else {
            (target, "h.object_id", "h.object_id = ANY($3) AND h.new_value = to_jsonb($2::text)")
        };
        let rows = self.rows(
            &format!(
                "SELECT DISTINCT ON ({far}) {far}, CASE WHEN (h.sync_id IS NULL OR h.sync_id IS DISTINCT FROM r._first_sync) AND NOT EXISTS (
                            SELECT 1 FROM sepia.history m WHERE m.property = '_level' AND (m.object_type, m.object_id) IN ((h.object_type, h.object_id), ($5, h.new_value #>> '{{}}')))
                        THEN {HAPPENED}::date::text END, h.source
                 FROM sepia.history h LEFT JOIN sepia.syncs s ON s.id = h.sync_id JOIN {} r ON r._id = h.object_id
                 WHERE h.object_type = $1 AND h.property = $4 AND {wheres} ORDER BY {far}, h.id DESC",
                table(owner)
            ),
            &[&owner, &id, &ids, &format!("link:{declared}"), &if forward { target } else { ty }],
        )?;
        for r in &rows {
            let object = format!("{target}/{}", r.get::<_, String>(0));
            if let Some(one) = shown.iter_mut().find(|s| s["object"] == json!(object)) {
                one["from"] = json!({ "since": r.get::<_, Option<String>>(1), "source": r.get::<_, Option<String>>(2) });
            }
        }
        Ok(())
    }

    fn link_meaning(&self, ty: &str, name: &str) -> String {
        if let Some(l) = self.object_type(ty).and_then(|t| t.links.get(name)) {
            return l.meaning.clone();
        }
        // An inverse is declared on the type it comes from.
        for t in self.compiled.ontology.object_types.values() {
            for l in t.links.values() {
                if l.to == ty && l.inverse == name {
                    return l.meaning.clone();
                }
            }
        }
        String::new()
    }

    /// The model's measures for this one record: each record function, worked out at the reader's clearance. One that
    /// gives records is counted. Each says the read that gives it again, so a number can cite where it came from.
    fn measures_part(&mut self, call: &mut Call<'_>, ty: &str, id: &str, object: &str) -> Result<Value, Refusal> {
        let t = self.object_type(ty).expect("visible checked");
        let mut columns = Vec::new();
        let mut measures = Vec::new();
        let mut withheld_count = 0;
        for (name, f) in &t.functions {
            if f.over == "set" {
                continue;
            }
            if !self.readable_member(call, ty, name) {
                withheld_count += 1;
                continue;
            }
            let gives_records = f.returns == "list" && f.of.as_ref().is_some_and(|of| self.compiled.ontology.object_types.contains_key(of));
            let (expression, read) = if gives_records {
                (format!("count({name})"), json!({ "tool": "linked", "args": { "object": object, "link": name } }))
            } else {
                (name.clone(), json!({ "tool": "compute", "args": { "object": object, "function": name } }))
            };
            columns.push(self.column(call, ty, "r", name, &expression, true)?);
            let mut entry = json!({ "part": item_id(object, "measures", name), "name": name, "meaning": f.meaning, "returns": if gives_records { "integer" } else { f.returns.as_str() }, "read": read });
            if gives_records {
                entry["counts"] = json!(f.of);
            }
            if let Some(unit) = &f.unit {
                entry["unit"] = json!(unit);
            }
            measures.push(entry);
        }
        let mut values = self.select_one(call, ty, id, object, &columns)?;
        for entry in &mut measures {
            let name = entry["name"].as_str().unwrap_or_default().to_string();
            entry["value"] = values.remove(&name).unwrap_or(Value::Null);
        }
        let mut out = json!({ "part": part_id(object, "measures"), "measures": measures });
        if withheld_count > 0 {
            out["withheld"] = json!(withheld_count);
        }
        Ok(out)
    }

    /// What's open on the record now, and what was. A signal shows only to someone who could read everything behind
    /// it, so one they can't read isn't counted either.
    fn signals_part(&mut self, call: &mut Call<'_>, ty: &str, id: &str, object: &str, when: &When<'_>) -> Result<Value, Refusal> {
        if let Some(then) = when.then {
            return self.signals_then(call, ty, id, object, then, when.levels);
        }
        let ids = self.ids_of(ty, id)?;
        let opened: HashMap<String, String> = self
            .rows("SELECT rule, opened_at::text FROM sepia.flags WHERE object_type = $1 AND object_id = ANY($2) AND kind = 'rule' AND closed_at IS NULL", &[&ty, &ids])?
            .iter()
            .map(|r| (r.get(0), r.get(1)))
            .collect();
        let mut open = Vec::new();
        for mut flag in self.open_flags(call, ty, id)?.as_array().cloned().unwrap_or_default() {
            let item = match (flag["rule"].as_str(), flag["id"].as_i64()) {
                (_, Some(n)) => format!("f{n}"),
                (Some(rule), None) => rule.to_string(),
                _ => continue,
            };
            if flag.get("id").is_none()
                && let Some(at) = flag["rule"].as_str().and_then(|r| opened.get(r))
            {
                flag["opened_at"] = json!(at);
            }
            flag["part"] = json!(item_id(object, "signals", &item));
            open.push(flag);
        }
        let mut past = Vec::new();
        for row in self.stored_flags(call, ty, &ids, Some(id), "f.closed_at IS NOT NULL", PAST_SIGNALS)? {
            let (n, kind, rule, severity): (i64, String, Option<String>, String) = (row.get(0), row.get(1), row.get(2), row.get(3));
            let mut flag = json!({ "part": item_id(object, "signals", &format!("f{n}")), "kind": kind, "severity": severity, "opened_at": row.get::<_, String>(5), "closed_at": row.get::<_, Option<String>>(6) });
            if let Some(rule) = rule {
                if let Some(r) = self.object_type(ty).and_then(|t| t.rules.get(&rule)) {
                    flag["meaning"] = json!(r.meaning);
                }
                flag["rule"] = json!(rule);
            }
            if let Some(message) = row.get::<_, Option<String>>(4) {
                flag["message"] = untrusted(json!(message));
            }
            past.push(flag);
        }
        Ok(json!({ "part": part_id(object, "signals"), "open": open, "past": past }))
    }

    /// The signals as they stood at a time: those stored as open then, and those closed by then. A rule's signal has
    /// the same id it has today, so a part an agent cited then is found again. A time it happened while the record was
    /// above the reader shows as when they could first see it.
    fn signals_then(&mut self, call: &mut Call<'_>, ty: &str, id: &str, object: &str, then: &Then, levels: &Levels) -> Result<Value, Refusal> {
        let ids = self.ids_of(ty, id)?;
        let at = then.sql();
        let level = call.actor.clearance.level as i32;
        let mut parts = Vec::new();
        for (open, condition) in [(true, format!("f.opened_at <= {at} AND (f.closed_at IS NULL OR f.closed_at > {at})")), (false, format!("f.closed_at <= {at}"))] {
            let mut flags = Vec::new();
            for row in self.stored_flags(call, ty, &ids, Some(id), &condition, PAST_SIGNALS)? {
                let (n, kind, rule, severity): (i64, String, Option<String>, String) = (row.get(0), row.get(1), row.get(2), row.get(3));
                // Each in the shape a read today gives it: an open rule's signal by its rule, one raised by hand or by
                // an action as it was raised, and a closed one with when it opened and closed.
                let rule_open = open && kind == "rule";
                let item = match (&rule, rule_open) {
                    (Some(rule), true) => rule.clone(),
                    _ => format!("f{n}"),
                };
                let mut flag = json!({ "part": item_id(object, "signals", &item), "severity": severity });
                if !rule_open {
                    flag["kind"] = json!(kind);
                } else if let Some(path) = row.get::<_, Option<Value>>(10).map(|e| e["path"].clone()).filter(Value::is_array) {
                    flag["path"] = path;
                }
                if open && !rule_open {
                    flag["id"] = json!(n);
                    if let Some(evidence) = row.get::<_, Option<Value>>(10) {
                        flag["evidence"] = untrusted(evidence);
                    }
                    if let Some(person) = row.get::<_, Option<String>>(11) {
                        flag["raised_by"] = json!(person);
                    }
                    if let Some(run) = row.get::<_, Option<i64>>(12) {
                        flag["run"] = json!(run);
                    }
                }
                if let Some(opened) = levels.seen_from(row.get(8), &row.get::<_, String>(5), level) {
                    flag["opened_at"] = json!(opened);
                }
                if !open
                    && let Some(closed) = row.get::<_, Option<String>>(6)
                {
                    flag["closed_at"] = json!(levels.seen_from(row.get::<_, Option<i64>>(9).unwrap_or(i64::MAX), &closed, level));
                }
                if let Some(rule) = rule {
                    let model = self.object_type(ty).and_then(|t| t.rules.get(&rule));
                    if let Some(r) = model.filter(|_| rule_open || !open) {
                        flag["meaning"] = json!(r.meaning);
                        if rule_open {
                            flag["suggests"] = json!(r.suggests);
                        }
                    }
                    flag["rule"] = json!(rule);
                }
                if let Some(message) = row.get::<_, Option<String>>(4) {
                    flag["message"] = untrusted(json!(message));
                }
                flags.push(flag);
            }
            parts.push(flags);
        }
        let past = parts.pop().unwrap_or_default();
        let open = parts.pop().unwrap_or_default();
        Ok(json!({ "part": part_id(object, "signals"), "open": open, "past": past }))
    }

    /// Stored flags on some records of one type that the reader may read: everything behind each has to be readable,
    /// through the same conditions `flags` uses. `on` is a record of the type the condition is checked on.
    fn stored_flags(&mut self, call: &mut Call<'_>, ty: &str, ids: &[String], on: Option<&str>, condition: &str, limit: i64) -> Result<Vec<postgres::Row>, Refusal> {
        let (readable, hidden) = self.rule_reach(call, ty)?;
        let level = call.actor.clearance.level as i32;
        let held: Vec<String> = call.actor.clearance.compartments.iter().cloned().collect();
        // A record's flags can sit on the ids it replaced, so its own are checked on the record they're on now.
        let join = if on.is_some() { "r._id = $6" } else { "r._id = f.object_id" };
        let sql = format!(
            "SELECT f.id, f.kind, f.rule, f.severity, f.message, f.opened_at::text, f.closed_at::text, f.object_id, {opened}, {closed}, f.evidence, f.raised_by, f.run_id
             FROM sepia.flags f JOIN {target} r ON {join}
             WHERE f.object_type = $1 AND f.object_id = ANY($2) AND {condition} AND r._level <= $3 AND f.level <= $3 AND f.compartments <@ $4
               AND (f.kind <> 'rule' OR f.rule = ANY($5)){hidden}
             ORDER BY COALESCE(f.closed_at, f.opened_at) DESC, f.id DESC LIMIT {limit}",
            target = table(ty),
            opened = micros("f.opened_at"),
            closed = micros("f.closed_at"),
        );
        match on {
            Some(on) => self.rows(&sql, &[&ty, &ids, &level, &held, &readable, &on]),
            None => self.rows(&sql, &[&ty, &ids, &level, &held, &readable]),
        }
    }

    /// What happened to the record, newest first: its values changing, signals opening and closing, actions proposed,
    /// decided and done, agents' notes and people's comments, with the signals and actions on the records it links to.
    /// As of a time, only what had happened by then. Nothing on the record from while it was above the reader shows,
    /// today or as of then.
    fn history_part(&mut self, call: &mut Call<'_>, ty: &str, id: &str, object: &str, most: usize, when: &When<'_>) -> Result<Value, Refusal> {
        let t = self.object_type(ty).expect("visible checked");
        let ids = self.ids_of(ty, id)?;
        let mut events: Vec<Event> = Vec::new();
        let level = call.actor.clearance.level;

        // Values changing, for what the reader may read.
        let mut allowed = vec!["source_missing".to_string(), "merged_from".to_string(), "merge_undone".to_string()];
        allowed.extend(t.properties.keys().filter(|n| self.readable_member(call, ty, n)).cloned());
        allowed.extend(t.links.keys().filter(|n| self.readable_member(call, ty, n)).map(|n| format!("link:{n}")));
        // A record merged into this one that's still part of it can be split off again, today, by a person.
        let still_merged: Vec<String> = if when.then.is_none() && call.actor.kind == "person" && call.actor.via.is_none() {
            self.rows("SELECT from_id FROM sepia.merges WHERE object_type = $1 AND into_id = $2", &[&ty, &id])?.iter().map(|r| r.get(0)).collect()
        } else {
            Vec::new()
        };
        // A change from while the record was above the reader is left out before anything is counted, so it can't make
        // the history say there's more. They're read a page at a time until one more than `most` is kept.
        let (mut more, mut kept, mut before) = (false, 0, i64::MAX);
        'pages: loop {
            let rows = self.rows(
                &format!(
                    "SELECT h.id, h.property, h.old_value, h.new_value, {HAPPENED}::text, h.source, h.run_id, {}, h.actor
                     FROM sepia.history h LEFT JOIN sepia.syncs s ON s.id = h.sync_id
                     WHERE h.object_type = $1 AND h.object_id = ANY($2) AND h.property = ANY($3) AND h.id < $4{} ORDER BY h.id DESC LIMIT {HISTORY_PAGE}",
                    micros(HAPPENED),
                    when.upto(HAPPENED),
                ),
                &[&ty, &ids, &allowed, &before],
            )?;
            for row in &rows {
                before = row.get(0);
                if !when.levels.readable(row.get(7), level as i32) {
                    continue;
                }
                if kept == most {
                    more = true;
                    break 'pages;
                }
                kept += 1;
                let stored: String = row.get(1);
                let mut old = row.get::<_, Option<Value>>(2).unwrap_or(Value::Null);
                let mut new = row.get::<_, Option<Value>>(3).unwrap_or(Value::Null);
                let name = match stored.strip_prefix("link:") {
                    Some(link) => {
                        old = self.linked_value(call, ty, link, old)?;
                        new = self.linked_value(call, ty, link, new)?;
                        link.to_string()
                    }
                    None => {
                        if let Mem::Property(p) = self.checker.member(ty, &stored)
                            && holds_text(&p)
                        {
                            (old, new) = (untrusted(old), untrusted(new));
                        }
                        stored
                    }
                };
                // A merge that's been undone names the other record, which is its own again, so only a reader who may read it sees it.
                if (name == "merge_undone" || name == "merged_from")
                    && let Some(other) = new.as_str().map(str::to_string)
                    && !still_merged.contains(&other)
                    && self.current_id(ty, &other)? != id
                {
                    let other_id = self.current_id(ty, &other)?;
                    let found = self.rows(&format!("SELECT 1 FROM {} WHERE _id = $1 AND _level <= $2", table(ty)), &[&other_id, &(level as i32)])?;
                    if found.is_empty() {
                        new = withheld();
                        call.withheld.push(format!("{object}.history"));
                    }
                }
                let at: String = row.get(4);
                let mut event = json!({ "part": item_id(object, "history", &format!("h{}", row.get::<_, i64>(0))), "at": at, "kind": "value", "property": name, "from": old, "to": new, "source": row.get::<_, Option<String>>(5) });
                if let Some(run) = row.get::<_, Option<i64>>(6) {
                    event["run"] = json!(run);
                }
                if let Some(by) = row.get::<_, Option<String>>(8) {
                    event["by"] = json!(by);
                }
                if name == "merged_from"
                    && let Some(folded) = event["to"].as_str()
                    && still_merged.iter().any(|m| m == folded)
                {
                    event["undo"] = json!({ "object": object, "merged": format!("{ty}/{folded}") });
                }
                events.push(Event { at, value: event });
            }
            if rows.len() < HISTORY_PAGE {
                break;
            }
        }
        // A change to a value the reader can't read isn't counted or marked, because a count or a mark would move when
        // only that value changed. The audit log still says something was left out. A change of level isn't a value.
        let hidden = self.rows(
            &format!(
                "SELECT 1 FROM sepia.history h LEFT JOIN sepia.syncs s ON s.id = h.sync_id
                 WHERE h.object_type = $1 AND h.object_id = ANY($2) AND NOT h.property = ANY($3) AND h.property <> '_level'{} LIMIT 1",
                when.upto(HAPPENED),
            ),
            &[&ty, &ids, &allowed],
        )?;
        if !hidden.is_empty() {
            call.withheld.push(format!("{object}.history"));
        }

        // Signals and actions, on this record and on the records it links to. As of a time, a linked record has to
        // have been within the reader's clearance then, as well as now.
        let mut about: Vec<(String, Vec<String>, bool)> = vec![(ty.to_string(), ids.clone(), true)];
        for name in self.checker.member_names(ty) {
            let target = match self.checker.member(ty, &name) {
                Mem::One(target) | Mem::Many(target) => target,
                _ => continue,
            };
            if target == "Document" || !self.readable_member(call, ty, &name) || !self.can_read_type(call.actor, &target) {
                continue;
            }
            let translator = Translator::new(&self.compiled.ontology, Mode::Guarded(level), None, &self.next);
            let (_, linked) = translator.link_ids(ty, &name, &text(id)).map_err(cant_translate)?;
            let then_level = when.then.map(|then| format!(" AND {} <= {level}", level_then(&target, "r._id", "r._level", then))).unwrap_or_default();
            let found: Vec<String> = self
                .rows(&format!("SELECT r._id FROM {} r WHERE r._id IN ({linked}) AND r._level <= {level}{then_level} ORDER BY r._id LIMIT {LINKED_IN_HISTORY}", table(&target)), &[])?
                .iter()
                .map(|r| r.get(0))
                .collect();
            if found.is_empty() {
                continue;
            }
            match about.iter_mut().find(|(t, _, own)| *t == target && !own) {
                Some((_, list, _)) => list.extend(found.into_iter().filter(|f| !ids.contains(f))),
                None => about.push((target, found, false)),
            }
        }
        let until = when.then.map_or(i64::MAX, |t| t.micros);
        let flags_then = when.then.map(|then| format!("f.opened_at <= {}", then.sql())).unwrap_or_else(|| "TRUE".to_string());
        for (on_type, on_ids, own) in about {
            let on = own.then_some(id);
            // What happened on the record itself while it was above the reader doesn't show.
            let shown = |t: i64| t <= until && (!own || when.levels.readable(t, level as i32));
            for row in self.stored_flags(call, &on_type, &on_ids, on, &flags_then, most as i64 + 1)? {
                let n: i64 = row.get(0);
                let record = format!("{on_type}/{}", row.get::<_, String>(7));
                let base = json!({ "kind": row.get::<_, String>(1), "rule": row.get::<_, Option<String>>(2), "severity": row.get::<_, String>(3) });
                let mut opened = json!({ "part": item_id(object, "history", &format!("f{n}.opened")), "kind": "signal_opened", "signal": base.clone() });
                let opened_at: String = row.get(5);
                opened["at"] = json!(opened_at);
                if let Some(message) = row.get::<_, Option<String>>(4) {
                    opened["signal"]["message"] = untrusted(json!(message));
                }
                if !own {
                    opened["about"] = json!(record);
                    call.records.push(record.clone());
                }
                if let Some(closed_at) = row.get::<_, Option<String>>(6)
                    && shown(row.get::<_, Option<i64>>(9).unwrap_or(i64::MAX))
                {
                    let mut closed = json!({ "part": item_id(object, "history", &format!("f{n}.closed")), "at": closed_at, "kind": "signal_closed", "signal": base });
                    if !own {
                        closed["about"] = json!(record);
                    }
                    events.push(Event { at: closed_at, value: closed });
                }
                if shown(row.get(8)) {
                    events.push(Event { at: opened_at, value: opened });
                }
            }
            more |= self.run_events(call, &on_type, &on_ids, object, own, most, when, &mut events)?;
            if own {
                more |= self.note_events(call, &on_type, &on_ids, object, most, when, &mut events)?;
                more |= self.comment_events(call, &on_type, &on_ids, object, most, when, &mut events)?;
            }
        }

        events.sort_by(|a, b| b.at.cmp(&a.at));
        if events.len() > most {
            events.truncate(most);
            more = true;
        }
        let mut out = json!({ "part": part_id(object, "history"), "events": events.into_iter().map(|e| e.value).collect::<Vec<_>>() });
        if more {
            out["more"] = json!(true);
        }
        Ok(out)
    }

    /// Each action on these records the reader may see: when it was proposed and by whom, each decision on it, how it
    /// ended, and each emailed reply to what it sent. As of a time, only what had happened by then, and without where it
    /// stands now.
    ///
    /// Runs are read a page at a time, newest first, until `most + 1` the reader may see are found, so runs they can't
    /// see never push those they can out of the list. Past `HIDDEN_PAGES` pages it stops, and says there may be more.
    #[allow(clippy::too_many_arguments)]
    fn run_events(&mut self, call: &mut Call<'_>, ty: &str, ids: &[String], object: &str, own: bool, most: usize, when: &When<'_>, events: &mut Vec<Event>) -> Result<bool, Refusal> {
        let until = when.then.map_or(i64::MAX, |t| t.micros);
        let level = call.actor.clearance.level as i32;
        let shown = |t: i64| t <= until && (!own || when.levels.readable(t, level));
        let (mut before, mut seen, mut pages) = (i64::MAX, 0, 0);
        loop {
        let rows = self.rows(
            &format!(
                "SELECT {}, {}, {} FROM sepia.runs WHERE object_type = $1 AND object_id = ANY($2) AND id < $3{} ORDER BY id DESC LIMIT {}",
                crate::acting::VIEW,
                micros("created_at"),
                micros("finished_at"),
                when.upto("created_at"),
                most + 1,
            ),
            &[&ty, &ids, &before],
        )?;
        for row in &rows {
            let (run, action): (i64, String) = (row.get(0), row.get(3));
            before = run;
            let on: Option<String> = row.get(2);
            if !self.run_visible(call, ty, on.as_deref(), &action)? || !shown(row.get(crate::acting::VIEW_COLUMNS)) {
                continue;
            }
            seen += 1;
            let view = self.view_of(call, row)?;
            let about = (!own).then(|| view["object"].clone());
            let with_about = |mut event: Value| {
                if let Some(about) = &about {
                    event["about"] = about.clone();
                }
                event
            };
            let created: String = row.get(17);
            let mut proposed = json!({
                "part": item_id(object, "history", &format!("r{run}.proposed")),
                "at": created,
                "kind": "proposed",
                "run": run,
                "action": action,
                "by": view["proposed_by"],
                "by_kind": view["proposed_by_kind"],
                "reason": view["reason"],
                "state": view["state"],
            });
            if when.then.is_some() {
                proposed.as_object_mut().expect("an object").remove("state");
            }
            events.push(Event { at: created, value: with_about(proposed) });
            let decided = self.rows(&format!("SELECT person_id, at::text, {} FROM sepia.approvals WHERE run_id = $1 ORDER BY at", micros("at")), &[&run])?;
            for (n, (decision, row)) in view["decisions"].as_array().cloned().unwrap_or_default().into_iter().zip(&decided).enumerate() {
                if !shown(row.get(2)) {
                    continue;
                }
                let at: String = row.get(1);
                events.push(Event {
                    at: at.clone(),
                    value: with_about(json!({
                        "part": item_id(object, "history", &format!("r{run}.decided.{}", n + 1)),
                        "at": at,
                        "kind": "decided",
                        "run": run,
                        "action": action,
                        "by": decision["person"],
                        "decision": decision["decision"],
                        "note": decision["note"],
                    })),
                });
            }
            if let Some(finished) = view["finished_at"].as_str().map(str::to_string)
                && shown(row.get::<_, Option<i64>>(crate::acting::VIEW_COLUMNS + 1).unwrap_or(i64::MAX))
            {
                let mut event = json!({
                    "part": item_id(object, "history", &format!("r{run}.finished")),
                    "at": finished,
                    "kind": "finished",
                    "run": run,
                    "action": action,
                    "state": view["state"],
                });
                for key in ["result", "message", "settled_by", "stopped_by"] {
                    if let Some(value) = view.get(key) {
                        event[key] = value.clone();
                    }
                }
                events.push(Event { at: finished, value: with_about(event) });
            }
            // Replies are read at the decision's level, which `run_visible` has just checked.
            for reply in self.replies_to(call, &[(run, ty.to_string(), action.clone())])? {
                if !shown(reply.micros) {
                    continue;
                }
                let mut value = reply.value;
                value["part"] = json!(item_id(object, "history", &format!("r{run}.reply{}", value["reply"])));
                value["action"] = json!(action);
                events.push(Event { at: reply.at, value: with_about(value) });
            }
            if seen > most {
                return Ok(false);
            }
        }
        pages += 1;
        if rows.len() <= most {
            return Ok(false);
        }
        if pages >= HIDDEN_PAGES {
            return Ok(true);
        }
        }
    }

    /// Agents' notes on the record, which their writer's clearance guards like a reason.
    /// They're read a page at a time until `most + 1` the reader may see are found, as runs are.
    #[allow(clippy::too_many_arguments)]
    fn note_events(&mut self, call: &mut Call<'_>, ty: &str, ids: &[String], object: &str, most: usize, when: &When<'_>, events: &mut Vec<Event>) -> Result<bool, Refusal> {
        let objects: Vec<String> = ids.iter().map(|i| format!("{ty}/{i}")).collect();
        let level = call.actor.clearance.level as i32;
        let held: Vec<String> = call.actor.clearance.compartments.iter().cloned().collect();
        let (mut before, mut seen) = (i64::MAX, 0);
        for _ in 0..HIDDEN_PAGES {
            let rows = self.rows(
                &format!(
                    "SELECT id, agent, text, created_at::text, {} FROM sepia.agent_notes WHERE object = ANY($1) AND level <= $2 AND compartments <@ $3 AND id < $4{} ORDER BY id DESC LIMIT {}",
                    micros("created_at"),
                    when.upto("created_at"),
                    most + 1,
                ),
                &[&objects, &level, &held, &before],
            )?;
            for row in &rows {
                before = row.get(0);
                if !when.levels.readable(row.get(4), level) {
                    continue;
                }
                let at: String = row.get(3);
                events.push(Event {
                    at: at.clone(),
                    value: json!({ "part": item_id(object, "history", &format!("n{}", row.get::<_, i64>(0))), "at": at, "kind": "note", "by": row.get::<_, String>(1), "by_kind": "agent", "text": untrusted(json!(row.get::<_, String>(2))) }),
                });
                seen += 1;
                if seen > most {
                    return Ok(false);
                }
            }
            if rows.len() <= most {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// People's comments on the record, each with who it mentions, and agents' answers to them. They're read at
    /// the record's level, so whoever got this far, having passed `visible`, reads them all. Their words are people's,
    /// or a model's, so they're marked as untrusted text. An agent's answer shows each number only to a reader who
    /// could read it themselves (`answer_for`), and a comment that mentions an agent says whether it's still reading.
    #[allow(clippy::too_many_arguments)]
    fn comment_events(&mut self, call: &mut Call<'_>, ty: &str, ids: &[String], object: &str, most: usize, when: &When<'_>, events: &mut Vec<Event>) -> Result<bool, Refusal> {
        let objects: Vec<String> = ids.iter().map(|i| format!("{ty}/{i}")).collect();
        let level = call.actor.clearance.level as i32;
        let (mut before, mut seen) = (i64::MAX, 0);
        for _ in 0..HIDDEN_PAGES {
        let rows = self.rows(
            &format!(
                "SELECT c.id, c.author, c.text, c.mentions, c.created_at::text, {}, c.answers, c.facts, c.level, c.compartments, c.session_id IS NOT NULL OR c.answers IS NOT NULL,
                        (SELECT COALESCE(json_agg(json_build_object('agent', w.agent, 'state', w.state) ORDER BY w.id), '[]') FROM sepia.agent_work w WHERE w.comment_id = c.id)
                 FROM sepia.comments c WHERE c.object = ANY($1) AND c.id < $2{} ORDER BY c.id DESC LIMIT {}",
                micros("c.created_at"),
                when.upto("c.created_at"),
                most + 1,
            ),
            &[&objects, &before],
        )?;
        for row in &rows {
            before = row.get(0);
            // One written while the record was above the reader doesn't show.
            if !when.levels.readable(row.get(5), level) {
                continue;
            }
            let at: String = row.get(4);
            let comment: i64 = row.get(0);
            let mut value = json!({
                "part": item_id(object, "history", &format!("c{comment}")),
                "at": at,
                "kind": "comment",
                "by": row.get::<_, String>(1),
                "by_kind": "person",
                "text": untrusted(json!(row.get::<_, String>(2))),
                "mentions": row.get::<_, Vec<String>>(3),
            });
            if row.get::<_, bool>(10) {
                let written = Need { level: row.get::<_, Option<i32>>(8).unwrap_or(i32::MAX).max(0) as usize, compartments: row.get::<_, Option<Vec<String>>>(9).unwrap_or_default().into_iter().collect() };
                let facts = row.get::<_, Option<Value>>(7).unwrap_or(json!([]));
                let shown = self.answer_for(call, &row.get::<_, String>(2), &facts, &written)?;
                value["kind"] = json!("answer");
                value["by_kind"] = json!("agent");
                value["text"] = shown["text"].clone();
                value["facts"] = shown["facts"].clone();
                value["answers"] = json!(row.get::<_, Option<i64>>(6).map(|c| item_id(object, "history", &format!("c{c}"))));
            } else if let Some(asked) = row.get::<_, Option<Value>>(11).filter(|a| a.as_array().is_some_and(|a| !a.is_empty())) {
                // The agents it mentions, and whether each is still reading or has answered.
                let asked: Vec<Value> = asked
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|w| {
                        let state = match w["state"].as_str() {
                            Some("due" | "running") => "reading",
                            Some("done") => "answered",
                            _ => "couldnt_answer",
                        };
                        json!({ "agent": w["agent"], "state": state })
                    })
                    .collect();
                value["asked"] = json!(asked);
            }
            events.push(Event { at: at.clone(), value });
            seen += 1;
            if seen > most {
                return Ok(false);
            }
        }
        if rows.len() <= most {
            return Ok(false);
        }
        }
        Ok(true)
    }

    /// The actions the reader may run on this record, with typed parameters, who may run them, the approvals they
    /// need, what the action says matters before doing it, and whether it's allowed now.
    fn actions_part(&mut self, call: &mut Call<'_>, ty: &str, id: &str, object: &str) -> Result<Value, Refusal> {
        let t = self.object_type(ty).expect("visible checked");
        let mut actions = Vec::new();
        let mut withheld_count = 0;
        for (name, action) in &t.actions {
            if action.target == "none" {
                continue;
            }
            let need = self.run_need(ty, name);
            if !call.actor.clearance.covers(&need) {
                withheld_count += 1;
                continue;
            }
            let eyes = self.eyes_for(call, ty, name);
            let allowed = match action.allowed_if.as_deref() {
                None => json!(true),
                Some(condition) => self.allowed_now(ty, name, id, condition)?,
            };
            let params: Vec<Value> = action
                .params
                .iter()
                .filter(|(param, _)| call.actor.clearance.covers(&self.param_need(ty, name, param)))
                .map(|(param, p)| json!({ "name": param, "type": p.ty, "meaning": p.meaning, "required": p.required, "unit": p.unit, "values": p.values, "of": p.of }))
                .collect();
            let context: Vec<Value> = action
                .context
                .iter()
                .filter(|item| self.check(ty, item).is_ok_and(|checked| self.covers(call.actor, ty, &checked.reads)))
                .map(|item| json!(item))
                .collect();
            let mut entry = json!({
                "part": item_id(object, "actions", name),
                "action": name,
                "meaning": action.meaning,
                "use_when": action.use_when,
                "params": params,
                "may_run": self.need_named(&need),
                "eyes": eyes,
                "approvals_needed": eyes / 2,
                "context": context,
                "allowed_now": allowed,
                "undo": match &action.undo {
                    sepia_ontology::model::Undo::Irreversible => json!("irreversible"),
                    sepia_ontology::model::Undo::Action { action, .. } => json!(action),
                },
                "prepare": { "tool": "prepare_action", "args": { "object": object, "action": name } },
            });
            if let Some(cases) = crate::tools::eyes_cases(&self.compiled.ontology, ty, name, call.actor.clearance.level) {
                entry["eyes_when"] = cases;
            }
            if let Some(system) = crate::acting::calls_out(action) {
                entry["calls"] = json!(system);
            }
            if let Some(run) = self.run_in_progress(ty, id, name)? {
                entry["in_progress"] = json!(run);
                entry["allowed_now"] = json!(false);
            }
            actions.push(entry);
        }
        // Every run still live on the record that the reader may see: waiting, sent or unknown, including one of an
        // action that creates records or that the model no longer has, so a person can decide or settle it.
        let ids = self.ids_of(ty, id)?;
        let live = self.rows(
            "SELECT id, action FROM sepia.runs WHERE object_type = $1 AND object_id = ANY($2) AND state IN ('waiting', 'pending', 'unknown') ORDER BY id",
            &[&ty, &ids],
        )?;
        let mut runs = Vec::new();
        for row in &live {
            let (run, action): (i64, String) = (row.get(0), row.get(1));
            if self.run_visible(call, ty, Some(id), &action)? {
                runs.push(run);
            }
        }
        let mut out = json!({ "part": part_id(object, "actions"), "actions": actions, "runs": runs });
        if withheld_count > 0 {
            out["withheld"] = json!(withheld_count);
        }
        Ok(out)
    }

    /// A clearance in the model's own names. It's always one the reader holds, so it names nothing hidden.
    fn need_named(&self, need: &Need) -> Value {
        let level = self.compiled.ontology.levels.get(need.level).cloned().unwrap_or_default();
        json!({ "level": level, "compartments": need.compartments })
    }
}

/// The parts asked for, in the ontology's order. All of them when none are named.
pub(super) fn wanted_parts(args: &Value) -> Result<Vec<String>, Refusal> {
    let Some(asked) = args.get("parts").filter(|p| !p.is_null()) else { return Ok(PARTS.iter().map(|p| p.to_string()).collect()) };
    let fix = format!("Name parts from: {}.", PARTS.join(", "));
    let asked = asked.as_array().ok_or_else(|| Refusal::new("bad_parts", "`parts` is a list of part names.", fix.clone()))?;
    let mut names = Vec::new();
    for part in asked {
        let name = part.as_str().ok_or_else(|| Refusal::new("bad_parts", "`parts` is a list of part names.", fix.clone()))?;
        if !PARTS.contains(&name) {
            return Err(Refusal::new("unknown_part", format!("A record has no part `{name}`."), fix.clone()));
        }
        names.push(name.to_string());
    }
    Ok(PARTS.iter().filter(|p| names.iter().any(|n| n == *p)).map(|p| p.to_string()).collect())
}

/// The tools this answers, as the toolkit lists and runs them (see `crate::tools::Tool`).
pub(crate) const TOOLS: &[Tool] = &[
    Tool::listed("read", Who::Anyone, 60, read_definition, |e, c, a| e.read_object(c, a)),
];

fn read_definition() -> Value {
    json!({
        "name": "read",
        "description": "Reads one record as the ontology defines it, in the same parts for every type: identity (its type, meaning, title, key values and state), values (each property with the system, table and column it came from and when it last changed), links (handles to what it's connected to, grouped by link, with counts), measures (the model's functions for this record, each with the read that gives it again), signals (open and past), history (what happened to it, newest first) and actions (what you may run on it, with typed parameters and the approvals they need). Ask for only the parts you need with `parts`; identity always comes back. Each part and each item has a `part` id: cite those as what you read. What you can't read isn't named: it's counted as `withheld`.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "object": record_param(),
                "parts": { "type": "array", "items": { "type": "string", "enum": ["identity", "values", "links", "measures", "signals", "history", "actions"] }, "description": "The parts to read. All of them when left out." },
                "first": { "type": "integer", "description": "How many records each link lists, at most 25. Defaults to 5. The rest are counted." },
                "history": { "type": "integer", "description": "How many events the history holds, at most 200. Defaults to 50." },
                "as_of": { "type": "string", "description": "A past time, such as 2026-11-17T09:30:00Z, to read the record as it stood then, at your clearance now. Values and signals are as they were, and links where the history holds them; measures and actions, and any link marked `shows: today`, are today's. Leave it out to read the record as it is now." }
            },
            "required": ["object"]
        }
    })
}
