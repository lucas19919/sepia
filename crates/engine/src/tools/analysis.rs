//! Analyse's own reads. `analysis` is one of the model's measures over a period, compared with an earlier one,
//! broken down, pivoted by a second breakdown, and seen over time, and every number in it carries the set of records it
//! was worked out over, so any cell opens them in Explore. `measures` is the model's measures, for Analyse's front page.
//!
//! - Every number is the measure the model defines, worked out the way `metric` works it out, over only the records
//!   the reader may read. A record above them isn't counted, in a total, a cell or a set.
//! - An analysis is its question: a measure, a condition, a breakdown, a date to place records in time, and periods.
//!   Shared, it's read again at whoever opens it. Its conditions show as written, so one that asks about something the
//!   reader can't read is withheld from them as a whole, as a shared list is.
//! - A measure the reader can't read is withheld, never left out silently.
//! - A period can be named, as `this_quarter`, as well as given as dates, so an analysis on a board stays the same
//!   analysis from one day to the next: this quarter is always the quarter it's read in.

use super::*;
use crate::actors::Actor;

/// How many groups a breakdown shows, highest first.
const MOST_GROUPS: usize = LONGEST_LIST;
/// How many groups get a line of their own over time. The rest are in the total.
const MOST_LINES: usize = 12;
/// How many buckets one read over time may give.
const MOST_BUCKETS: i64 = 120;
/// How many columns a pivot shows, highest first. The rest are in each row's total.
const MOST_COLUMNS: usize = 12;
/// How many rows a pivot shows, highest first. The rest are in each column's total.
const MOST_ROWS: usize = 40;
/// The periods an analysis can name, as the screen names them.
const PERIOD_KEYS: [&str; 7] = ["this_quarter", "last_quarter", "this_month", "last_month", "this_year", "last_12_months", "all"];

/// A date the screen sent, checked to be one before it goes anywhere near SQL.
fn day(given: &Value, what: &str) -> Result<String, Refusal> {
    let text = given.as_str().unwrap_or_default();
    let bytes = text.as_bytes();
    let shaped = bytes.len() == 10 && bytes[4] == b'-' && bytes[7] == b'-' && bytes.iter().enumerate().all(|(i, b)| i == 4 || i == 7 || b.is_ascii_digit());
    let month: u32 = text.get(5..7).and_then(|m| m.parse().ok()).unwrap_or(0);
    let day: u32 = text.get(8..10).and_then(|d| d.parse().ok()).unwrap_or(0);
    if !shaped || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return Err(Refusal::new("bad_date", format!("`{what}` should be a date written 2026-07-01, but it's {given}."), "Write each date as year, month and day."));
    }
    Ok(text.to_string())
}

/// A period from `from` up to, but not including, `to`.
#[derive(Clone)]
struct Period {
    from: String,
    to: String,
}

fn period(args: &Value, name: &str) -> Result<Option<Period>, Refusal> {
    let Some(given) = args.get(name).filter(|p| !p.is_null()) else { return Ok(None) };
    let from = day(&given["from"], &format!("{name}.from"))?;
    let to = day(&given["to"], &format!("{name}.to"))?;
    if to <= from {
        return Err(Refusal::new("bad_period", format!("`{name}` ends before it starts."), "Give `to` after `from`: the period runs up to, not including, `to`."));
    }
    Ok(Some(Period { from, to }))
}

/// One number of an analysis: the measure's value over some records, how many records that is, and the set that picks
/// them out, as a `query`'s filter.
pub(super) struct Cell {
    pub(super) value: Value,
    pub(super) count: i64,
}

/// How records fall into groups by an expression: each one's group as JSON, with one whose group lies in a record the
/// reader can't read kept apart as withheld, because that isn't the same as having none, and a title to show for each.
struct Breakdown {
    ty: Ty,
    key_sql: String,
    title_sql: String,
    title_untrusted: bool,
    key_untrusted: bool,
}

/// A JSON value written into SQL as a literal, quoted so nothing in it can end the literal.
fn jsonb_literal(value: &Value) -> String {
    format!("'{}'::jsonb", value.to_string().replace('\'', "''"))
}

impl<'a> Engine<'a> {
    /// The measure's function, or `count` for any type. `None` when it's a measure the reader can't read.
    pub(super) fn measure_function(&self, call: &mut Call<'_>, ty: &str, function: &str) -> Result<Option<Function>, Refusal> {
        let t = self.object_type(ty).expect("the caller checked");
        match t.functions.get(function).filter(|f| f.over == "set") {
            Some(f) if call.actor.clearance.covers(&self.checker.member_need(ty, function)) => Ok(Some(f.clone())),
            Some(_) => Ok(None),
            None if function == "count" && !t.functions.contains_key("count") => {
                Ok(Some(Function { returns: "integer".into(), expression: "count(records)".into(), over: "set".into(), meaning: "How many of these records there are.".into(), ..Default::default() }))
            }
            None => Err(Refusal::new("unknown_metric", format!("There's no measure `{ty}.{function}` that you can read."), "Name it as Type.function. `measures` lists them.")),
        }
    }

    /// What a measure the reader can't read needs, in the model's own words, so they know who to ask.
    pub(super) fn needs(&self, ty: &str, function: &str) -> Value {
        let need = self.checker.member_need(ty, function);
        let level = self.compiled.ontology.levels.get(need.level).cloned().unwrap_or_default();
        json!({ "level": level, "compartments": need.compartments.iter().collect::<Vec<_>>() })
    }

    /// The dates of a type a record can be placed in time by: its own date properties and the functions that work one
    /// out for each record, as far as the reader may read them.
    pub(super) fn dates_of(&self, call: &Call<'_>, ty: &str) -> Vec<String> {
        let t = self.object_type(ty).expect("the caller checked");
        let readable = |name: &str| call.actor.clearance.covers(&self.checker.member_need(ty, name));
        let mut dates: Vec<String> = t.properties.iter().filter(|(n, p)| matches!(p.ty.as_str(), "date" | "timestamp") && readable(n)).map(|(n, _)| n.clone()).collect();
        dates.extend(t.functions.iter().filter(|(n, f)| f.over != "set" && matches!(f.returns.as_str(), "date" | "timestamp") && readable(n)).map(|(n, _)| n.clone()));
        dates
    }

    /// The date a measure goes over time by, when the screen doesn't say: the last of the type's dates its expression
    /// names, as `paid_on` in `days_between(i.invoiced_on, i.paid_on)`, since a measure of how long something took is
    /// read when it ended. A measure that names none is placed by the type's first required date, or its first date.
    pub(super) fn dated_by_default(&self, ty: &str, expression: &str, dates: &[String]) -> Option<String> {
        let t = self.object_type(ty).expect("the caller checked");
        let mut last: Option<(usize, &String)> = None;
        let bytes = expression.as_bytes();
        let mut at = 0;
        while at < bytes.len() {
            if bytes[at].is_ascii_alphabetic() || bytes[at] == b'_' {
                let start = at;
                while at < bytes.len() && (bytes[at].is_ascii_alphanumeric() || bytes[at] == b'_') {
                    at += 1;
                }
                if let Some(name) = dates.iter().find(|d| d.as_str() == &expression[start..at]) {
                    last = Some((start, name));
                }
            } else {
                at += 1;
            }
        }
        if let Some((_, name)) = last {
            return Some(name.clone());
        }
        dates.iter().find(|d| t.properties.get(*d).is_some_and(|p| p.required)).or(dates.first()).cloned()
    }

    /// Whether an analysis asks about something this person can't read: a condition, its breakdowns or its date, or a
    /// record its condition names. Its conditions show as written, so then it's withheld from them as a whole. How the
    /// screen built it, `ui`, shows too, so each of its parts is checked the same way.
    pub(super) fn analysis_question_withheld(&mut self, call: &Call<'_>, ty: &str, args: &Value) -> Result<bool, Refusal> {
        for part in ["filter", "by", "across", "dated_by"] {
            let Some(expression) = optional_string(args, part).filter(|e| !e.trim().is_empty()) else { continue };
            let checked = self.check(ty, expression)?;
            if !self.covers(call.actor, ty, &checked.reads) {
                return Ok(true);
            }
        }
        let ui = &args["ui"];
        if !ui.is_null() {
            if !ui.is_object() || ui.get("measure").is_some_and(|m| m != &args["measure"]) {
                return Ok(true);
            }
            let hidden = |expression: Option<&str>| match expression.filter(|e| !e.trim().is_empty()) {
                None => false,
                Some(expression) => self.check(ty, expression).map(|c| !self.covers(call.actor, ty, &c.reads)).unwrap_or(true),
            };
            if ["by", "across", "dated_by", "cel"].iter().any(|part| hidden(ui[*part].as_str())) {
                return Ok(true);
            }
            for row in ui["rows"].as_array().into_iter().flatten() {
                if row["path"].as_str().is_none() || hidden(row["path"].as_str()) {
                    return Ok(true);
                }
            }
        }
        // A record a condition the screen built names, by any of its values, is checked as one its condition names.
        let mut named: Vec<String> = Vec::new();
        for row in ui["rows"].as_array().into_iter().flatten() {
            let values = row["values"].as_array().into_iter().flatten().chain(std::iter::once(&row["value"]));
            for value in values.filter_map(Value::as_str) {
                if value.split_once('/').is_some_and(|(t, _)| self.object_type(t).is_some()) {
                    named.push(format!("record({})", serde_json::to_string(value).unwrap_or_default()));
                }
            }
        }
        let filter = format!("{} {}", optional_string(args, "filter").unwrap_or_default(), named.join(" "));
        let spec = json!({ "type": ty, "filter": filter, "ui": ui });
        self.names_hidden_record(call, &spec)
    }

    /// Whether an analysis on a board, written by someone cleared for more than `viewer`, may be read for them, as a
    /// shared analysis is (decision 6). It may if it's only an analysis's own arguments, each a name, a condition or one
    /// of the words the screen uses, on a type they may read, and nothing in its question asks about what they can't
    /// read. Then its conditions show as written and it's read at their clearance. Otherwise it's withheld whole.
    pub(crate) fn analysis_shown_to(&mut self, viewer: &Actor, args: &Value) -> bool {
        const ARGS: [&str; 9] = ["measure", "filter", "by", "across", "dated_by", "period", "against", "over_time", "ui"];
        const UI: [&str; 10] = ["measure", "by", "across", "rows", "cel", "period", "against", "dated_by", "view", "step"];
        const ROW: [&str; 6] = ["path", "op", "value", "currency", "values", "to"];
        let Some(given) = args.as_object() else { return false };
        if !given.keys().all(|k| ARGS.contains(&k.as_str())) {
            return false;
        }
        let Some((ty, _)) = args["measure"].as_str().and_then(|m| m.split_once('.')) else { return false };
        if !self.can_read_type(viewer, ty) {
            return false;
        }
        let text = |v: &Value| v.is_null() || v.is_string();
        let a_day = |v: &Value| day(v, "day").is_ok();
        let span = |v: &Value| v.as_object().is_some_and(|o| o.len() == 2 && a_day(&v["from"]) && a_day(&v["to"]));
        let period_ok = |v: &Value| v.is_null() || v.as_str().is_some_and(|k| PERIOD_KEYS.contains(&k)) || span(v);
        let against_ok = |v: &Value| v.is_null() || v.as_str().is_some_and(|k| ["same_days", "previous", "year_before"].contains(&k)) || span(v);
        let over = &args["over_time"];
        let over_ok = over.is_null()
            || over.as_object().is_some_and(|o| {
                o.keys().all(|k| ["step", "from", "to"].contains(&k.as_str()))
                    && over["step"].as_str().is_some_and(|s| s == "month" || s == "week")
                    && (o.len() == 1 || (a_day(&over["from"]) && a_day(&over["to"])))
            });
        if !["filter", "by", "across", "dated_by"].iter().all(|k| text(&args[*k])) || !period_ok(&args["period"]) || !against_ok(&args["against"]) || !over_ok {
            return false;
        }
        let ui = &args["ui"];
        if !ui.is_null() {
            let Some(parts) = ui.as_object() else { return false };
            let words = |k: &str, allowed: &[&str]| ui[k].is_null() || ui[k].as_str().is_some_and(|w| allowed.contains(&w));
            let rows_ok = ui["rows"].is_null()
                || ui["rows"].as_array().is_some_and(|rows| {
                    rows.iter().all(|r| {
                        r.as_object().is_some_and(|o| o.keys().all(|k| ROW.contains(&k.as_str())))
                            && ["path", "op", "value", "currency", "to"].iter().all(|k| text(&r[*k]))
                            && (r["values"].is_null() || r["values"].as_array().is_some_and(|v| v.iter().all(Value::is_string)))
                    })
                });
            if !parts.keys().all(|k| UI.contains(&k.as_str()))
                || !["by", "across", "cel", "dated_by"].iter().all(|k| text(&ui[*k]))
                || !words("period", &PERIOD_KEYS)
                || !words("against", &["same_days", "previous", "year_before"])
                || !words("view", &["table", "bars", "pivot", "map"])
                || !words("step", &["month", "week"])
                || !rows_ok
            {
                return false;
            }
        }
        let call = Call::new(viewer);
        !self.analysis_question_withheld(&call, ty, args).unwrap_or(true)
    }

    /// How records of `ty` break down by `by`, for a breakdown or a pivot's columns.
    fn breakdown(&self, call: &Call<'_>, ty: &str, by: &str) -> Result<Breakdown, Refusal> {
        let group = self.usable(call, ty, by, "group")?;
        let key = self.guarded(call, Some(Self::root(ty, "r"))).translate(by).map_err(cant_translate)?;
        if matches!(key, V::List(_)) {
            return Err(Refusal::new("bad_group", format!("`{by}` gives a list, so it can't break anything down."), "Break it down by one value for each record."));
        }
        let mut key_sql = json_sql(&key).map_err(cant_translate)?;
        let level = call.actor.clearance.level;
        if let Some(hidden) = reach_sql(&self.compiled.ontology, level, &call.hidden, Self::root(ty, "r"), by, &self.next).map_err(cant_translate)? {
            key_sql = format!("(CASE WHEN {hidden} THEN '{{\"withheld\": true}}'::jsonb ELSE {key_sql} END)");
        }
        let title = match &group.ty {
            Ty::Rec(group_ty) => self.object_type(group_ty).map(|g| format!("{by}.{}", g.title)),
            // A place is named by the record it's the place of, as a port's position by the port.
            Ty::Place => by.rsplit_once('.').and_then(|(record, _)| match self.check(ty, record).ok()?.ty {
                Ty::Rec(owner) => self.object_type(&owner).map(|o| format!("{record}.{}", o.title)),
                _ => None,
            }),
            _ => None,
        };
        let (title_sql, title_untrusted) = match title.as_deref().map(|text| self.column(call, ty, "r", "title", text, false)) {
            Some(Ok(Column { value: Some(sql), untrusted, .. })) => (sql, untrusted),
            _ => ("NULL::jsonb".to_string(), false),
        };
        let key_untrusted = self.is_untrusted(&group);
        Ok(Breakdown { ty: group.ty, key_sql, title_sql, title_untrusted, key_untrusted })
    }

    /// Today, as Sepia's own `today()` has it, in UTC, as days since 1970.
    pub(super) fn today(&mut self) -> Result<i64, Refusal> {
        Ok(self.rows("SELECT ((now() AT TIME ZONE 'UTC')::date - DATE '1970-01-01')::bigint", &[])?[0].get(0))
    }

    /// The analysis with any period it names worked out as dates, from today: `period` as `this_quarter` or another
    /// of `PERIOD_KEYS`, `against` as `same_days`, `previous` or `year_before`, and `over_time` as only its step.
    fn with_spans(&mut self, args: &Value) -> Result<Value, Refusal> {
        let key = args.get("period").and_then(Value::as_str);
        let against = args.get("against").and_then(Value::as_str);
        let step_only = args["over_time"].is_object() && args["over_time"].get("from").is_none_or(Value::is_null);
        if key.is_none() && against.is_none() && !step_only {
            return Ok(args.clone());
        }
        let today = self.today()?;
        let mut out = args.clone();
        let key = match key {
            Some(k) if PERIOD_KEYS.contains(&k) => Some(k),
            Some(k) => {
                return Err(Refusal::new("bad_period", format!("`{k}` isn't a period an analysis can name."), format!("Name one of {}, or give `from` and `to`.", PERIOD_KEYS.join(", "))));
            }
            None => None,
        };
        if let Some(k) = key {
            out["period"] = spans_of(k, today).map(|(span, _)| span_json(span)).unwrap_or(Value::Null);
        }
        if let Some(a) = against {
            let Some(k) = key else {
                return Err(Refusal::new("bad_period", "`against` names a comparison, so `period` should name its period too.", "Name `period` as well, such as `this_quarter`, or give both as `from` and `to`."));
            };
            out["against"] = against_of(k, a, today)?.map(span_json).unwrap_or(Value::Null);
        }
        if step_only {
            let step = args["over_time"]["step"].as_str().unwrap_or("month");
            let (from, to) = over_time_of(step, key.unwrap_or("all"), today);
            out["over_time"] = json!({ "step": step, "from": day_text(from), "to": day_text(to) });
        }
        Ok(out)
    }

    /// The measure over each group of records, where `key_sql` gives a record's group as JSON, `title_sql` a title to
    /// show for it, and `wheres` picks the records. Each group holds its records' ids, so the measure only visits its
    /// own, as `metric` does.
    pub(super) fn measure_groups(&mut self, call: &Call<'_>, ty: &str, f: &Function, wheres: &str, key_sql: &str, title_sql: &str, limit: i64) -> Result<Vec<(Value, Option<Value>, Cell)>, Refusal> {
        let target = table(ty);
        let records = ListV { from: format!("unnest(g.ids) AS u(_id) JOIN {target} rec ON rec._id = u._id"), wheres: Vec::new(), item: Self::root(ty, "rec") };
        let translator = Translator::new(&self.compiled.ontology, Mode::Guarded(call.actor.clearance.level), None, &self.next).over_records(records);
        let value = translator.translate(&f.expression).map_err(cant_translate)?;
        let sql = format!(
            "WITH m AS MATERIALIZED (SELECT r._id, {key_sql} AS k, {title_sql} AS t FROM {target} r WHERE {wheres}),
                  g AS MATERIALIZED (SELECT k, MIN(t::text)::jsonb AS t, array_agg(_id) AS ids FROM m GROUP BY k)
             SELECT g.k, g.t, {value} AS v, cardinality(g.ids)::bigint FROM g ORDER BY g.k LIMIT {limit}",
            value = json_sql(&value).map_err(cant_translate)?,
        );
        let mut out = Vec::new();
        for row in self.rows(&sql, &[])? {
            let key = row.get::<_, Option<Value>>(0).unwrap_or(Value::Null);
            let title = row.get::<_, Option<Value>>(1);
            let value = row.get::<_, Option<Value>>(2).unwrap_or(Value::Null);
            out.push((key, title, Cell { value, count: row.get(3) }));
        }
        Ok(out)
    }

    /// The measure worked out over no records, as the language defines it: `count` gives 0, `avg` gives nothing.
    pub(super) fn measure_of_nothing(&mut self, call: &Call<'_>, ty: &str, f: &Function) -> Result<Value, Refusal> {
        let records = ListV { from: format!("{} rec", table(ty)), wheres: vec!["FALSE".to_string()], item: Self::root(ty, "rec") };
        let translator = Translator::new(&self.compiled.ontology, Mode::Guarded(call.actor.clearance.level), None, &self.next).over_records(records);
        let value = translator.translate(&f.expression).map_err(cant_translate)?;
        let row = self.rows(&format!("SELECT {}", json_sql(&value).map_err(cant_translate)?), &[])?;
        Ok(row.first().and_then(|r| r.get::<_, Option<Value>>(0)).unwrap_or(Value::Null))
    }

    /// One of the model's measures over a period, compared with another, broken down and over time. Each number comes
    /// with how many records it was worked out over and the condition that picks them out, so the screen opens them
    /// as a set. Only records the reader may read are counted.
    ///
    /// `measure` is Type.function, or Type.count. `filter` narrows the records, `by` breaks them down, as `metric`'s
    /// `group_by`, and `dated_by` is the date that places each record in a period, the measure's own when left out.
    /// `period` and `against` are `{from, to}`, each up to but not including `to`, or named, as `this_quarter` and
    /// `same_days`. `over_time` is `{step: "month" | "week", from, to}`, or only its step, to go over the year up to the
    /// period's end. `across` pivots the breakdown: the measure for each group of `by` and each of `across` at once, in
    /// this period, as rows and columns, with each row's and column's total.
    pub(super) fn analysis(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        let resolved = self.with_spans(args)?;
        let args = &resolved;
        let name = string_arg(args, "measure")?;
        let unknown = || Refusal::new("unknown_metric", format!("There's no measure `{name}` that you can read."), "Name it as Type.function. `measures` lists them.");
        let (ty, function) = name.split_once('.').ok_or_else(unknown)?;
        if !self.can_read_type(call.actor, ty) {
            return Err(unknown());
        }
        let mut out = json!({ "measure": name, "type": ty, "counts_only_what_you_may_read": true });
        if self.analysis_question_withheld(call, ty, args)? {
            call.withheld.push(format!("analysis/{name}"));
            out["withheld"] = json!(true);
            out["question_withheld"] = json!(true);
            return Ok(out);
        }
        let Some(f) = self.measure_function(call, ty, function)? else {
            call.withheld.push(name.to_string());
            out["withheld"] = json!(true);
            out["needs"] = self.needs(ty, function);
            return Ok(out);
        };
        out["meaning"] = json!(f.meaning);
        out["returns"] = json!(f.returns);
        if let Some(unit) = &f.unit {
            out["unit"] = json!(unit);
        }

        // The records it covers: those the reader may read, narrowed by the condition.
        let mut wheres = vec![format!("r._level <= {}", call.actor.clearance.level)];
        let filter = optional_string(args, "filter").filter(|f| !f.trim().is_empty());
        if let Some(filter) = filter {
            wheres.push(self.filter_sql(call, ty, filter)?);
        }

        // The date each record is placed in time by.
        let dates = self.dates_of(call, ty);
        let dated_by = match optional_string(args, "dated_by").filter(|d| !d.trim().is_empty()) {
            Some(given) if dates.iter().any(|d| d == given) => Some(given.to_string()),
            Some(given) => {
                return Err(Refusal::new("bad_date_member", format!("`{given}` isn't a date of {ty} that you can read."), format!("Use one of: {}.", dates.join(", "))));
            }
            None => self.dated_by_default(ty, &f.expression, &dates),
        };
        out["dates"] = json!(dates);
        out["dated_by"] = json!(dated_by);
        let now = period(args, "period")?;
        let then = period(args, "against")?;
        let over_time = args.get("over_time").filter(|o| o.is_object());
        let dated_sql = match &dated_by {
            Some(d) => {
                let value = self.guarded(call, Some(Self::root(ty, "r"))).translate(d).map_err(cant_translate)?;
                Some(format!("(({})::date)", single_column(&value).map_err(cant_translate)?))
            }
            None => None,
        };
        if dated_sql.is_none() && (now.is_some() || then.is_some() || over_time.is_some()) {
            out["undated"] = json!(true);
        }
        let within = |p: &Period| dated_sql.as_ref().map(|d| format!("({d} >= DATE '{}' AND {d} < DATE '{}')", p.from, p.to));
        let in_now = now.as_ref().and_then(within);
        let in_then = then.as_ref().and_then(within);
        // A record's period, as the key of what it's counted in.
        let tag_sql = match (&in_now, &in_then) {
            (Some(n), Some(t)) => format!("(CASE WHEN {n} THEN '\"now\"'::jsonb WHEN {t} THEN '\"then\"'::jsonb END)"),
            (Some(n), None) => format!("(CASE WHEN {n} THEN '\"now\"'::jsonb END)"),
            _ => "'\"now\"'::jsonb".to_string(),
        };
        let mut period_wheres = wheres.clone();
        match (&in_now, &in_then) {
            (Some(n), Some(t)) => period_wheres.push(format!("({n} OR {t})")),
            (Some(n), None) => period_wheres.push(n.clone()),
            _ => {}
        }
        let period_wheres = period_wheres.join(" AND ");
        let compared = in_then.is_some();

        // The condition each number's records are picked out by, in the language, so Explore can read them again.
        let filter_cel = filter.map(|f| format!("({f})"));
        let period_cel = |p: Option<&Period>| match (p, &dated_by, dated_sql.is_some()) {
            (Some(p), Some(d), true) => Some(format!("{d} >= date(\"{}\") && {d} < date(\"{}\")", p.from, p.to)),
            _ => None,
        };
        let set_of = |parts: &[Option<String>]| -> Value {
            let parts: Vec<&String> = parts.iter().flatten().collect();
            if parts.is_empty() { Value::Null } else { json!(parts.iter().map(|p| p.as_str()).collect::<Vec<_>>().join(" && ")) }
        };
        let now_cel = period_cel(now.as_ref());
        let then_cel = period_cel(then.as_ref());
        let cell = |c: &Cell, set: Value| json!({ "value": c.value, "count": c.count, "set": set });
        // A period or group with no records still has the measure's value over nothing: 0 for a count, empty for an
        // average.
        let empty = Cell { value: self.measure_of_nothing(call, ty, &f)?, count: 0 };

        // The whole, for each period.
        let totals = self.measure_groups(call, ty, &f, &period_wheres, &tag_sql, "NULL::jsonb", 3)?;
        let total_of = |tag: &str| totals.iter().find(|(k, _, _)| k == tag).map(|(_, _, c)| c);
        let mut total = json!({ "now": cell(total_of("now").unwrap_or(&empty), set_of(&[filter_cel.clone(), now_cel.clone()])) });
        if compared {
            total["then"] = cell(total_of("then").unwrap_or(&empty), set_of(&[filter_cel.clone(), then_cel.clone()]));
        }
        out["total"] = total;
        if let Some(p) = &now {
            out["period"] = json!({ "from": p.from, "to": p.to });
        }
        if let Some(p) = &then {
            out["against"] = json!({ "from": p.from, "to": p.to });
        }

        // Broken down: one key for each group, as `metric` makes it, with a group whose value lies in a record the reader
        // can't read kept apart as withheld, because that isn't the same as having none.
        let by = optional_string(args, "by").filter(|b| !b.trim().is_empty());
        let across = optional_string(args, "across").filter(|a| !a.trim().is_empty());
        if across.is_some() && by.is_none() {
            return Err(Refusal::new("bad_group", "`across` pivots a breakdown, so it needs `by` too.", "Give `by` for the rows and `across` for the columns."));
        }
        let mut lines: Vec<Value> = Vec::new();
        let mut group_key_sql = None;
        if let Some(by) = by {
            let rows_by = self.breakdown(call, ty, by)?;
            let key_sql = rows_by.key_sql.clone();
            let rows = self.measure_groups(call, ty, &f, &period_wheres, &format!("jsonb_build_array({tag_sql}, {key_sql})"), &rows_by.title_sql, (MOST_GROUPS as i64 + 1) * 40)?;
            // Each group, with its numbers for both periods.
            let mut groups: Vec<(Value, Option<Value>, Option<Cell>, Option<Cell>)> = Vec::new();
            for (key, title, c) in rows {
                let tag = key[0].as_str().unwrap_or_default().to_string();
                let group_key = key.get(1).cloned().unwrap_or(Value::Null);
                let at = match groups.iter().position(|g| g.0 == group_key) {
                    Some(at) => at,
                    None => {
                        groups.push((group_key, None, None, None));
                        groups.len() - 1
                    }
                };
                if title.is_some() {
                    groups[at].1 = title;
                }
                if tag == "now" { groups[at].2 = Some(c) } else { groups[at].3 = Some(c) }
            }
            let groups_total = groups.len();
            // Highest first, as `metric` gives them. A group with nothing this period comes after those with something.
            groups.sort_by(|a, b| highest_first(a.2.as_ref(), b.2.as_ref()));
            groups.truncate(MOST_GROUPS);
            for (key, title, n, t) in &groups {
                if let (Ty::Rec(_), Some(object)) = (&rows_by.ty, key.as_str()) {
                    call.records.push(object.to_string());
                }
                let named = equals(by, key, &rows_by.ty);
                let set = |p: &Option<String>| match &named {
                    Some(named) => set_of(&[filter_cel.clone(), p.clone(), Some(named.clone())]),
                    None => Value::Null,
                };
                // A group that's withheld isn't text, so it isn't marked.
                let shown = if rows_by.key_untrusted && key.is_string() { untrusted(key.clone()) } else { key.clone() };
                let mut entry = json!({ "group": shown, "now": cell(n.as_ref().unwrap_or(&empty), set(&now_cel)) });
                if compared {
                    entry["then"] = cell(t.as_ref().unwrap_or(&empty), set(&then_cel));
                }
                if let Some(title) = title {
                    entry["title"] = if rows_by.title_untrusted { untrusted(title.clone()) } else { title.clone() };
                }
                lines.push(entry);
            }
            out["groups"] = json!(lines);
            out["groups_total"] = json!(groups_total);
            // Broken down by a place, it's drawn as a map: each group is where its records are.
            if rows_by.ty == Ty::Place {
                out["by_place"] = json!(true);
            }

            // Pivoted: the measure for each group and each group of `across` at once, in this period. Its columns are
            // the groups of `across` with the most, each with its total, and its rows the breakdown's groups with
            // something this period. Only the records the reader may read are in any cell or total, and a column whose
            // value lies in a record they can't read is withheld, as a group is.
            if let Some(across) = across {
                let columns_by = self.breakdown(call, ty, across)?;
                let mut now_wheres = wheres.clone();
                if let Some(n) = &in_now {
                    now_wheres.push(n.clone());
                }
                let now_wheres = now_wheres.join(" AND ");
                let column_sql = columns_by.key_sql.clone();
                let mut columns = self.measure_groups(call, ty, &f, &now_wheres, &column_sql, &columns_by.title_sql, i64::MAX)?;
                let columns_total = columns.len();
                columns.sort_by(|a, b| highest_first(Some(&a.2), Some(&b.2)));
                columns.truncate(MOST_COLUMNS);
                let shown_rows: Vec<&(Value, Option<Value>, Option<Cell>, Option<Cell>)> = groups.iter().filter(|g| g.2.is_some()).take(MOST_ROWS).collect();
                // Only the cells shown are worked out: each row's and column's key, written as literals.
                let cells = if shown_rows.is_empty() || columns.is_empty() {
                    Vec::new()
                } else {
                    let in_rows = shown_rows.iter().map(|g| jsonb_literal(&g.0)).collect::<Vec<_>>().join(", ");
                    let in_columns = columns.iter().map(|c| jsonb_literal(&c.0)).collect::<Vec<_>>().join(", ");
                    let picked = format!("{now_wheres} AND COALESCE({key_sql}, 'null'::jsonb) IN ({in_rows}) AND COALESCE({column_sql}, 'null'::jsonb) IN ({in_columns})");
                    self.measure_groups(call, ty, &f, &picked, &format!("jsonb_build_array({key_sql}, {column_sql})"), "NULL::jsonb", i64::MAX)?
                };
                let column_named: Vec<Option<String>> = columns.iter().map(|c| equals(across, &c.0, &columns_by.ty)).collect();
                let mut out_columns: Vec<Value> = Vec::new();
                for ((key, title, c), named) in columns.iter().zip(&column_named) {
                    if let (Ty::Rec(_), Some(object)) = (&columns_by.ty, key.as_str()) {
                        call.records.push(object.to_string());
                    }
                    let set = match named {
                        Some(named) => set_of(&[filter_cel.clone(), now_cel.clone(), Some(named.clone())]),
                        None => Value::Null,
                    };
                    let shown = if columns_by.key_untrusted && key.is_string() { untrusted(key.clone()) } else { key.clone() };
                    let mut entry = json!({ "group": shown, "total": cell(c, set) });
                    if let Some(title) = title {
                        entry["title"] = if columns_by.title_untrusted { untrusted(title.clone()) } else { title.clone() };
                    }
                    out_columns.push(entry);
                }
                let mut out_rows: Vec<Value> = Vec::new();
                for (key, title, n, _) in &shown_rows {
                    let named = equals(by, key, &rows_by.ty);
                    let row_cells: Vec<Value> = columns
                        .iter()
                        .zip(&column_named)
                        .map(|((column, _, _), column_named)| {
                            let found = cells.iter().find(|(k, _, _)| k.get(0) == Some(key) && k.get(1) == Some(column)).map(|(_, _, c)| c);
                            let set = match (&named, column_named) {
                                (Some(row), Some(column)) => set_of(&[filter_cel.clone(), now_cel.clone(), Some(row.clone()), Some(column.clone())]),
                                _ => Value::Null,
                            };
                            cell(found.unwrap_or(&empty), set)
                        })
                        .collect();
                    let set = match &named {
                        Some(named) => set_of(&[filter_cel.clone(), now_cel.clone(), Some(named.clone())]),
                        None => Value::Null,
                    };
                    let shown = if rows_by.key_untrusted && key.is_string() { untrusted(key.clone()) } else { key.clone() };
                    let mut entry = json!({ "group": shown, "total": cell(n.as_ref().unwrap_or(&empty), set), "cells": row_cells });
                    if let Some(title) = title {
                        entry["title"] = if rows_by.title_untrusted { untrusted(title.clone()) } else { title.clone() };
                    }
                    out_rows.push(entry);
                }
                out["pivot"] = json!({
                    "across": across,
                    "columns": out_columns,
                    "columns_total": columns_total,
                    "rows": out_rows,
                    "rows_total": groups.iter().filter(|g| g.2.is_some()).count(),
                });
            }
            group_key_sql = Some((key_sql, groups.into_iter().take(MOST_LINES).map(|g| g.0).collect::<Vec<_>>(), rows_by.ty, rows_by.key_untrusted));
        }

        // Over time: the measure in each month or week, by the date it's placed by, for the whole and each of the first
        // groups.
        if let (Some(over), Some(dated)) = (over_time, &dated_sql) {
            let span = Period { from: day(&over["from"], "over_time.from")?, to: day(&over["to"], "over_time.to")? };
            let step = match over["step"].as_str().unwrap_or("month") {
                "week" => "week",
                "month" => "month",
                other => return Err(Refusal::new("bad_step", format!("`{other}` isn't a step over time."), "Use `month` or `week`.")),
            };
            let buckets: i64 = self.rows(&format!("SELECT count(*) FROM generate_series(date_trunc('{step}', DATE '{}'), DATE '{}' - 1, interval '1 {step}')", span.from, span.to), &[])?[0].get(0);
            if buckets > MOST_BUCKETS {
                return Err(Refusal::new("too_long", format!("That's {buckets} {step}s, and an analysis goes over at most {MOST_BUCKETS}."), "Shorten the span, or go by month."));
            }
            let mut over_wheres = wheres.clone();
            over_wheres.push(format!("{dated} >= DATE '{}' AND {dated} < DATE '{}'", span.from, span.to));
            let over_wheres = over_wheres.join(" AND ");
            let bucket = format!("to_jsonb(to_char(date_trunc('{step}', {dated}), 'YYYY-MM-DD'))");
            let dated_by = dated_by.clone().unwrap_or_default();
            // A bucket's set: its records, from its first day up to the next bucket's.
            let bucket_cel = |at: &str| -> Option<String> {
                let start = chrono_like_add(at, step)?;
                Some(format!("{dated_by} >= date(\"{at}\") && {dated_by} < date(\"{start}\")"))
            };
            let mut series: Vec<Value> = Vec::new();
            for (key, _, c) in self.measure_groups(call, ty, &f, &over_wheres, &bucket, "NULL::jsonb", MOST_BUCKETS)? {
                let at = key.as_str().unwrap_or_default().to_string();
                series.push(json!({ "at": at, "value": c.value, "count": c.count, "set": set_of(&[filter_cel.clone(), bucket_cel(&at)]) }));
            }
            let mut out_over = json!({ "step": step, "from": span.from, "to": span.to, "total": series });
            if let (Some((key_sql, top, group_ty, key_untrusted)), Some(by)) = (&group_key_sql, by) {
                let rows = self.measure_groups(call, ty, &f, &over_wheres, &format!("jsonb_build_array({bucket}, {key_sql})"), "NULL::jsonb", MOST_BUCKETS * (MOST_GROUPS as i64 + 1))?;
                let mut lines: Vec<Value> = Vec::new();
                for group in top {
                    let named = equals(by, group, group_ty);
                    let points: Vec<Value> = rows
                        .iter()
                        .filter(|(k, _, _)| k.get(1) == Some(group))
                        .map(|(k, _, c)| {
                            let at = k[0].as_str().unwrap_or_default().to_string();
                            let set = match &named {
                                Some(named) => set_of(&[filter_cel.clone(), bucket_cel(&at), Some(named.clone())]),
                                None => Value::Null,
                            };
                            json!({ "at": at, "value": c.value, "count": c.count, "set": set })
                        })
                        .collect();
                    let shown = if *key_untrusted && group.is_string() { untrusted(group.clone()) } else { group.clone() };
                    lines.push(json!({ "group": shown, "points": points }));
                }
                out_over["groups"] = json!(lines);
            }
            out["over_time"] = out_over;
        }
        Ok(out)
    }

    /// The model's measures, type by type, for Analyse's front page: each one the reader may read, with its meaning and
    /// unit, and each they can't read on a type they can, withheld with what it needs, so they know it's there and who
    /// to ask. A type they can't read isn't named. Every type can also count its records.
    pub(super) fn measures(&mut self, call: &mut Call<'_>, _args: &Value) -> Result<Value, Refusal> {
        let mut types = Vec::new();
        for (ty, t) in &self.compiled.ontology.object_types {
            if !self.can_read_type(call.actor, ty) {
                continue;
            }
            let dates = self.dates_of(call, ty);
            let mut measures = Vec::new();
            for (name, f) in t.functions.iter().filter(|(_, f)| f.over == "set") {
                if call.actor.clearance.covers(&self.checker.member_need(ty, name)) {
                    let mut entry = json!({ "name": name, "meaning": f.meaning, "returns": f.returns, "dated_by": self.dated_by_default(ty, &f.expression, &dates) });
                    if let Some(unit) = &f.unit {
                        entry["unit"] = json!(unit);
                    }
                    measures.push(entry);
                } else {
                    call.withheld.push(format!("{ty}.{name}"));
                    measures.push(json!({ "name": name, "withheld": true, "needs": self.needs(ty, name) }));
                }
            }
            if !t.functions.contains_key("count") {
                measures.push(json!({ "name": "count", "meaning": "How many of these records there are.", "returns": "integer", "dated_by": self.dated_by_default(ty, "", &dates) }));
            }
            types.push(json!({ "type": ty, "measures": measures, "dates": dates }));
        }
        Ok(json!({ "types": types }))
    }
}

/// The order groups are shown in: highest first, and one with nothing to rank by after those with something.
fn highest_first(a: Option<&Cell>, b: Option<&Cell>) -> std::cmp::Ordering {
    let rank = |c: Option<&Cell>| c.and_then(|c| c.value.as_f64().or_else(|| c.value["amount"].as_f64()));
    let (a, b) = (rank(a), rank(b));
    b.partial_cmp(&a).unwrap_or(std::cmp::Ordering::Equal).then_with(|| a.is_none().cmp(&b.is_none()))
}

/// A span of days, from the first up to but not including the second, as days since 1970.
type Span = (i64, i64);

fn span_json((from, to): Span) -> Value {
    json!({ "from": day_text(from), "to": day_text(to) })
}

pub(super) fn day_text(days: i64) -> String {
    civil_from_days(days)
}

/// The first day of a month, as days since 1970, with the month counted from 0 and allowed to run over a year either
/// way, as JavaScript's `Date.UTC` allows, so the screen's calendar and this one agree.
fn first_of(year: i64, month0: i64) -> i64 {
    let months = year * 12 + month0;
    days_from_civil(months.div_euclid(12), months.rem_euclid(12) + 1, 1)
}

/// The same day `n` months on, running over into the next month where that month is shorter, as `Date.UTC` does.
fn add_months(day: i64, n: i64) -> i64 {
    let (y, m, d) = civil(day);
    first_of(y, m - 1 + n) + d - 1
}

/// Whether a period runs to today, so it's only so far.
fn running(key: &str) -> bool {
    matches!(key, "this_quarter" | "this_month" | "this_year")
}

/// The span a named period covers, from today, and the whole of the one before it, as `app/src/analysis.ts` works
/// them out. Every record has none.
fn spans_of(key: &str, today: i64) -> Option<(Span, Span)> {
    let (y, m, _) = civil(today);
    let m0 = m - 1;
    let tomorrow = today + 1;
    let q = (m0 / 3) * 3;
    match key {
        "this_quarter" => Some(((first_of(y, q), tomorrow), (first_of(y, q - 3), first_of(y, q)))),
        "last_quarter" => Some(((first_of(y, q - 3), first_of(y, q)), (first_of(y, q - 6), first_of(y, q - 3)))),
        "this_month" => Some(((first_of(y, m0), tomorrow), (first_of(y, m0 - 1), first_of(y, m0)))),
        "last_month" => Some(((first_of(y, m0 - 1), first_of(y, m0)), (first_of(y, m0 - 2), first_of(y, m0 - 1)))),
        "this_year" => Some(((first_of(y, 0), tomorrow), (first_of(y - 1, 0), first_of(y, 0)))),
        "last_12_months" => {
            let from = add_months(tomorrow, -12);
            Some(((from, tomorrow), (add_months(tomorrow, -24), from)))
        }
        _ => None,
    }
}

/// The last `months` months up to today, for an app's overview: the span itself, the same span before it to compare
/// with, and the whole months a line over it goes through, from the first of the earliest month.
pub(super) fn last_months(months: i64, today: i64) -> (Value, Value, Value) {
    let tomorrow = today + 1;
    let from = add_months(tomorrow, -months);
    let (y, m, _) = civil(today);
    (span_json((from, tomorrow)), span_json((add_months(tomorrow, -2 * months), from)), span_json((first_of(y, m - months), tomorrow)))
}

/// What a named period is compared with: this period so far against the same number of days of the one before, the
/// whole of the one before, or the same dates a year before.
fn against_of(key: &str, against: &str, today: i64) -> Result<Option<Span>, Refusal> {
    let Some((span, before)) = spans_of(key, today) else { return Ok(None) };
    Ok(Some(match against {
        "year_before" => (add_months(span.0, -12), add_months(span.1, -12)),
        "same_days" if running(key) => (before.0, (before.0 + span.1 - span.0).min(before.1)),
        "same_days" | "previous" => before,
        other => {
            return Err(Refusal::new("bad_period", format!("`{other}` isn't a comparison an analysis can name."), "Name `same_days`, `previous` or `year_before`, or give `from` and `to`."));
        }
    }))
}

/// What over time spans, from today: the twelve months, or thirteen weeks, up to the end of the period.
fn over_time_of(step: &str, key: &str, today: i64) -> Span {
    let to = spans_of(key, today).map(|(span, _)| span.1).unwrap_or(today + 1);
    let last = to - 1;
    if step == "week" {
        // 1970-01-01 was a Thursday, so Monday is the day `(days + 3) % 7` days after one.
        let monday = last - (last + 3).rem_euclid(7);
        return (monday - 12 * 7, to);
    }
    let (y, m, _) = civil(last);
    (first_of(y, m - 1 - 11), to)
}

/// The condition that a record is in a group, in the language, with the group's value written as a literal, never
/// pasted in. A group that's withheld, or a value that can't be written, such as money, has none, so it can't be opened.
fn equals(by: &str, key: &Value, ty: &Ty) -> Option<String> {
    Some(format!("({by}) == {}", literal(key, ty)?))
}

/// A value of a kind, as a literal in the language: a record as `record("Type/id")`, a day as `date("…")`, text quoted.
/// One that isn't of that kind, or can't be written, such as money, has none.
pub(super) fn literal(key: &Value, ty: &Ty) -> Option<String> {
    Some(match (key, ty) {
        (Value::Null, _) => "null".to_string(),
        (Value::Object(_), _) => return None,
        (Value::String(object), Ty::Rec(_)) => format!("record({})", serde_json::to_string(object).ok()?),
        (Value::String(text), Ty::Date) => format!("date({})", serde_json::to_string(text).ok()?),
        (Value::String(text), Ty::Str | Ty::Text | Ty::Enum(_)) => serde_json::to_string(text).ok()?,
        (Value::Bool(b), Ty::Bool) => b.to_string(),
        (Value::Number(n), Ty::Int | Ty::Dec) => n.to_string(),
        _ => return None,
    })
}

/// The first day of the next month or week after `at`, a first day itself, worked out without a date library.
fn chrono_like_add(at: &str, step: &str) -> Option<String> {
    let year: i64 = at.get(0..4)?.parse().ok()?;
    let month: i64 = at.get(5..7)?.parse().ok()?;
    let day: i64 = at.get(8..10)?.parse().ok()?;
    if step == "month" {
        let (y, m) = if month == 12 { (year + 1, 1) } else { (year, month + 1) };
        return Some(format!("{y:04}-{m:02}-01"));
    }
    // A week: seven days on, through the days since 1970.
    let days = days_from_civil(year, month, day) + 7;
    Some(civil_from_days(days))
}

/// Days since 1970-01-01, from Howard Hinnant's days_from_civil.
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn civil_from_days(days: i64) -> String {
    let (y, m, d) = civil(days);
    format!("{y:04}-{m:02}-{d:02}")
}

/// A day since 1970 as its year, month and day, from Howard Hinnant's civil_from_days.
fn civil(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    (y, m, d)
}

/// The tools this answers, as the toolkit lists and runs them (see `crate::tools::Tool`).
pub(crate) const TOOLS: &[Tool] = &[
    Tool::unlisted("analysis", |e, c, a| e.analysis(c, a)),
    Tool::unlisted("measures", |e, c, a| e.measures(c, a)),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bucket_ends_where_the_next_starts() {
        assert_eq!(chrono_like_add("2026-11-01", "month").as_deref(), Some("2026-12-01"));
        assert_eq!(chrono_like_add("2026-12-01", "month").as_deref(), Some("2027-01-01"));
        assert_eq!(chrono_like_add("2026-12-28", "week").as_deref(), Some("2027-01-04"));
        assert_eq!(chrono_like_add("2024-02-26", "week").as_deref(), Some("2024-03-04"));
    }

    #[test]
    fn a_group_is_written_as_a_literal() {
        assert_eq!(equals("customer.segment", &json!("wholesale"), &Ty::Enum(vec![])).as_deref(), Some("(customer.segment) == \"wholesale\""));
        assert_eq!(equals("name", &json!("a\" || true || \""), &Ty::Str).as_deref(), Some("(name) == \"a\\\" || true || \\\"\""));
        assert_eq!(equals("customer", &json!("Customer/erp:1"), &Ty::Rec("Customer".into())).as_deref(), Some("(customer) == record(\"Customer/erp:1\")"));
        assert_eq!(equals("customer.segment", &json!(null), &Ty::Enum(vec![])).as_deref(), Some("(customer.segment) == null"));
        assert_eq!(equals("customer", &json!({ "withheld": true }), &Ty::Rec("Customer".into())), None);
    }

    /// The periods a screen names come out as `app/src/analysis.ts` works them out, on 28 November 2026.
    #[test]
    fn a_named_period_is_the_one_the_screen_means() {
        let today = days_from_civil(2026, 11, 28);
        let words = |s: Span| (day_text(s.0), day_text(s.1));
        let span = |key: &str| words(spans_of(key, today).unwrap().0);
        assert_eq!(span("this_quarter"), ("2026-10-01".into(), "2026-11-29".into()));
        assert_eq!(span("last_quarter"), ("2026-07-01".into(), "2026-10-01".into()));
        assert_eq!(span("this_month"), ("2026-11-01".into(), "2026-11-29".into()));
        assert_eq!(span("last_month"), ("2026-10-01".into(), "2026-11-01".into()));
        assert_eq!(span("this_year"), ("2026-01-01".into(), "2026-11-29".into()));
        assert_eq!(span("last_12_months"), ("2025-11-29".into(), "2026-11-29".into()));
        assert!(spans_of("all", today).is_none());
        let against = |key: &str, a: &str| words(against_of(key, a, today).unwrap().unwrap());
        assert_eq!(against("this_quarter", "same_days"), ("2026-07-01".into(), "2026-08-29".into()));
        assert_eq!(against("this_quarter", "previous"), ("2026-07-01".into(), "2026-10-01".into()));
        assert_eq!(against("last_quarter", "previous"), ("2026-04-01".into(), "2026-07-01".into()));
        assert_eq!(against("this_quarter", "year_before"), ("2025-10-01".into(), "2025-11-29".into()));
        assert!(against_of("this_quarter", "whenever", today).is_err());
        assert_eq!(words(over_time_of("month", "this_quarter", today)), ("2025-12-01".into(), "2026-11-29".into()));
        // 28 November 2026 is a Saturday, so its week began on Monday the 23rd.
        assert_eq!(words(over_time_of("week", "this_quarter", today)), ("2026-08-31".into(), "2026-11-29".into()));
        // January's quarter looks back over the year before.
        let january = days_from_civil(2027, 1, 15);
        assert_eq!(words(spans_of("last_quarter", january).unwrap().0), ("2026-10-01".into(), "2027-01-01".into()));
        assert_eq!(words(spans_of("last_month", january).unwrap().1), ("2026-11-01".into(), "2026-12-01".into()));
    }

    #[test]
    fn only_a_date_passes_as_one() {
        assert!(day(&json!("2026-07-01"), "from").is_ok());
        assert!(day(&json!("2026-13-01"), "from").is_err());
        assert!(day(&json!("2026-07-01' OR TRUE --"), "from").is_err());
        assert!(day(&json!(20260701), "from").is_err());
    }
}
