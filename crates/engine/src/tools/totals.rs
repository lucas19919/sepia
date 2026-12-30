//! What a set's columns add up to. `totals` says how many records a set holds and what each column comes to, for the
//! whole set and, asked `by` something, for each group in it. A set is picked out and read as `query` does, at whoever
//! asks, so what they can't read is in no sum: a hidden record isn't counted, and a hidden value is only counted as
//! withheld.

use super::*;
use std::time::{Duration, Instant};

const MOST_COLUMNS: usize = 40;
/// A choice of more values than this is counted by how many different ones there are.
const MOST_CHOICES: usize = 40;
/// How long a column that's worked out for every record may take, and all such columns together. One that takes longer
/// is left out, saying so, and the rest still come.
const COLUMN_SECONDS: u64 = 2;
const COLUMNS_SECONDS: u64 = 4;

/// What the whole set's signals are kept under, which no group's key reads as.
const WHOLE: &str = "whole";

/// How a column's values are added up.
enum Adds {
    Number,
    Money { currency: String },
    Dates,
    Choice(Vec<String>),
    YesNo,
    /// Names and linked records don't add up, so how many different ones there are is counted.
    Different,
}

struct Added {
    path: String,
    adds: Adds,
    value: String,
    /// True where the value lies in a record the actor can't read.
    hidden: Option<String>,
}

impl Added {
    /// What the set's rows hold of this column, `i` its place among them.
    fn select(&self, i: usize) -> String {
        let hidden = self.hidden.as_deref().unwrap_or("FALSE");
        let value = if self.hidden.is_some() { format!("CASE WHEN {hidden} THEN NULL ELSE {} END", self.value) } else { self.value.clone() };
        let currency = match &self.adds {
            Adds::Money { currency } => format!("{currency} AS c{i}, "),
            _ => String::new(),
        };
        format!(", {value} AS v{i}, {currency}COALESCE({hidden}, TRUE) AS h{i}")
    }

    /// The column over a group of rows, as JSON. Over the whole set, `high` is what all but the highest few keep under.
    fn sum(&self, i: usize, whole: bool) -> String {
        let v = format!("v{i}");
        let high = if whole { format!(", 'high', percentile_cont(0.98) WITHIN GROUP (ORDER BY ({v})::float8)") } else { String::new() };
        let parts = match &self.adds {
            Adds::Number => format!("'kind', 'number', 'sum', sum({v}), 'average', round(avg({v})::numeric, 6), 'min', min({v}), 'max', max({v}){high}"),
            // Currencies can't be added, so a group with several has no sum.
            Adds::Money { .. } => {
                let c = format!("c{i}) FILTER (WHERE {v} IS NOT NULL");
                format!("'kind', 'money', 'sum', CASE WHEN min({c}) = max({c}) THEN sum({v}) END, 'average', CASE WHEN min({c}) = max({c}) THEN round(avg({v})::numeric, 6) END, 'min', CASE WHEN min({c}) = max({c}) THEN min({v}) END, 'max', CASE WHEN min({c}) = max({c}) THEN max({v}) END, 'currency', CASE WHEN min({c}) = max({c}) THEN min({c}) END, 'currencies', count(DISTINCT {c}){high}")
            }
            Adds::Dates => format!("'kind', 'dates', 'from', min({v}), 'to', max({v})"),
            Adds::Choice(values) => {
                let each: Vec<String> = values.iter().map(|value| format!("{0}, count(*) FILTER (WHERE ({v})::text = {0})", text(value))).collect();
                format!("'kind', 'choice', 'counts', jsonb_build_object({})", each.join(", "))
            }
            Adds::YesNo => format!("'kind', 'yes_no', 'yes', count(*) FILTER (WHERE {v}), 'no', count(*) FILTER (WHERE NOT {v})"),
            Adds::Different => format!("'kind', 'different', 'different', count(DISTINCT {v})"),
        };
        format!("jsonb_build_object({parts}, 'empty', count(*) FILTER (WHERE {v} IS NULL AND NOT h{i}), 'withheld_count', count(*) FILTER (WHERE h{i}))")
    }

    /// What groups are put in order by, the most first.
    fn order(&self, i: usize) -> String {
        match &self.adds {
            Adds::Number | Adds::Money { .. } => format!("sum(v{i})::float8"),
            Adds::Dates => format!("extract(epoch FROM max(v{i}))::float8"),
            Adds::YesNo => format!("(count(*) FILTER (WHERE v{i}))::float8"),
            Adds::Choice(_) | Adds::Different => format!("count(v{i})::float8"),
        }
    }
}

/// What a set is grouped by: each record's key, and the title a linked record is shown by.
struct Grouping {
    path: String,
    month: bool,
    records: bool,
    untrusted: bool,
}

/// One row of an answer: the whole set, or a group in it.
struct Summed {
    whole: bool,
    key: Option<Value>,
    title: Option<Value>,
    count: i64,
    groups: i64,
    columns: Vec<Value>,
}

impl Engine<'_> {
    pub(super) fn totals(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        let ty = string_arg(args, "type")?;
        self.readable_type(call, ty)?;
        let t = self.object_type(ty).expect("checked above");
        let paths: Vec<String> = args.get("columns").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
        if paths.len() > MOST_COLUMNS {
            return Err(Refusal::new("too_many_columns", format!("At most {MOST_COLUMNS} columns can be added up at once."), "Ask for fewer columns."));
        }
        let by = optional_string(args, "by").map(|path| self.grouping(call, ty, path)).transpose()?;
        let (limit, offset) = Self::limits(args)?;
        let sort = optional_string(args, "sort");

        // What's stored comes first and quickly. What's worked out for every record can take long, so each such column is
        // a question of its own, with a time to answer in. The one groups are ordered by has to come with them.
        let stored = |path: &str| t.properties.contains_key(path) || t.links.contains_key(path);
        let first: Vec<&String> = paths.iter().filter(|p| stored(p) || (by.is_some() && sort == Some(p.as_str()))).collect();
        let started = Instant::now();
        let mut columns = Map::new();
        let page = (by.is_some(), limit, offset);
        let mut rows = match self.summed(call, ty, args, by.as_ref(), &first, sort, page, None) {
            Err(slow) if slow.code == "too_slow" => return Err(slow),
            other => other?,
        };
        let mut names: Vec<String> = first.iter().map(|p| p.to_string()).collect();
        let keys: Vec<String> = rows.iter().filter(|r| !r.whole).map(|r| key_text(&r.key)).collect();
        for path in paths.iter().filter(|p| !first.contains(p)) {
            let found = if started.elapsed() > Duration::from_secs(COLUMNS_SECONDS) { None } else { self.in_time(|e| e.summed(call, ty, args, by.as_ref(), &[path], None, (by.is_some(), 0, 0), Some(&keys)))? };
            for row in &mut rows {
                let same = |r: &&Summed| r.whole == row.whole && (r.whole || key_text(&r.key) == key_text(&row.key));
                row.columns.push(match &found {
                    Some(found) => found.iter().find(same).map_or(Value::Null, |r| r.columns[0].clone()),
                    None => json!({ "too_slow": true }),
                });
            }
            names.push(path.clone());
        }

        let mut signals = if args.get("signals").and_then(Value::as_bool).unwrap_or(false) { Some(self.signals_in(call, ty, args, by.as_ref())?) } else { None };
        let named = |row: &Summed| -> Map<String, Value> { names.iter().cloned().zip(row.columns.iter().cloned()).collect() };
        let (mut total, mut groups_total) = (0, 0);
        let mut groups = Vec::new();
        for row in &rows {
            if row.whole {
                (total, groups_total) = (row.count, row.groups);
                columns = named(row);
                continue;
            }
            let by = by.as_ref().expect("only a grouped set has groups");
            let key = row.key.clone().unwrap_or(Value::Null);
            if by.records && let Some(object) = key.as_str() {
                call.records.push(object.to_string());
            }
            let mut group = json!({ "count": row.count, "columns": named(row) });
            if let Some(signals) = &mut signals {
                group["signals"] = json!(signals.remove(&key_text(&row.key)).unwrap_or_default());
            }
            group["value"] = if by.untrusted && key.is_string() { untrusted(key) } else { key };
            if let Some(title) = &row.title {
                group["title"] = if by.untrusted { untrusted(title.clone()) } else { title.clone() };
            }
            groups.push(group);
        }
        let mut out = json!({ "type": ty, "total": total, "columns": columns, "counts_only_what_you_may_read": true });
        if let Some(mut signals) = signals {
            out["signals"] = json!(signals.remove(WHOLE).unwrap_or_default());
        }
        if let Some(by) = &by {
            out["by"] = json!(by.path);
            out["groups"] = json!(groups);
            out["groups_total"] = json!(groups_total);
        }
        Ok(out)
    }

    /// Runs a question that may be too slow, and gives nothing if it was, leaving the call as it stood before.
    fn in_time<T>(&mut self, ask: impl FnOnce(&mut Self) -> Result<T, Refusal>) -> Result<Option<T>, Refusal> {
        self.client.batch_execute(&format!("SAVEPOINT in_time; SET LOCAL statement_timeout = '{COLUMN_SECONDS}s'"))?;
        match ask(self) {
            Ok(found) => {
                self.client.batch_execute(&format!("SET LOCAL statement_timeout = '{}'; RELEASE SAVEPOINT in_time", crate::engine::STATEMENT_TIMEOUT))?;
                Ok(Some(found))
            }
            Err(slow) if slow.code == "too_slow" => {
                self.client.batch_execute("ROLLBACK TO SAVEPOINT in_time; RELEASE SAVEPOINT in_time")?;
                Ok(None)
            }
            Err(refusal) => Err(refusal),
        }
    }

    /// What a set may be grouped by: a yes or no, a choice, a name, a linked record, or the month of a date.
    fn grouping(&self, call: &Call<'_>, ty: &str, path: &str) -> Result<Grouping, Refusal> {
        let checked = self.usable(call, ty, path, "group")?;
        if !matches!(checked.ty, Ty::Bool | Ty::Enum(_) | Ty::Str | Ty::Rec(_) | Ty::Date | Ty::Timestamp) {
            return Err(Refusal::new("bad_group", format!("`{path}` doesn't fall into groups."), "Group by a yes or no, a choice, a name, a date or a `one` link."));
        }
        Ok(Grouping {
            path: path.to_string(),
            month: matches!(checked.ty, Ty::Date | Ty::Timestamp),
            records: matches!(checked.ty, Ty::Rec(_)),
            untrusted: self.is_untrusted(&checked),
        })
    }

    /// Each group's key and title as SQL. A record whose group is hidden goes in a group that says so.
    fn group_sql(&self, call: &Call<'_>, ty: &str, by: &Grouping, joins: &Joins) -> Result<(String, String), Refusal> {
        let value = self.joined(call, ty, joins).translate(&by.path).map_err(cant_translate)?;
        let mut key = if by.month { format!("to_jsonb(to_char({}, 'YYYY-MM'))", single_column(&value).map_err(cant_translate)?) } else { json_sql(&value).map_err(cant_translate)? };
        let mut title = "NULL::jsonb".to_string();
        if let V::Rec { ty: linked, .. } = &value
            && let Some(g) = self.object_type(linked)
            && let Some((sql, _)) = self.title_for_group(call, ty, &format!("{}.{}", by.path, g.title), joins)
        {
            title = sql;
        }
        if let Some(hidden) = reach_sql(&self.compiled.ontology, call.actor.clearance.level, &call.hidden, Self::root(ty, "r"), &by.path, &self.next).map_err(cant_translate)? {
            key = format!("(CASE WHEN {hidden} THEN '{{\"withheld\": true}}'::jsonb ELSE {key} END)");
            title = format!("(CASE WHEN {hidden} THEN NULL ELSE {title} END)");
        }
        Ok((key, title))
    }

    /// One question over the set: the whole of it and, if it's grouped, a page of its groups or the ones `only` names.
    #[allow(clippy::too_many_arguments)]
    fn summed(&mut self, call: &mut Call<'_>, ty: &str, args: &Value, by: Option<&Grouping>, paths: &[&String], sort: Option<&str>, page: (bool, i64, i64), only: Option<&[String]>) -> Result<Vec<Summed>, Refusal> {
        // It reads the whole set, so the links it follows are joined.
        let joins = Joins::default();
        let wheres = self.set_sql(call, ty, args, &joins)?;
        // Each column that's asked for, or why it isn't added up.
        let mut asked: Vec<Result<Added, Value>> = Vec::new();
        for path in paths {
            asked.push(self.added(call, ty, path, &joins)?);
        }
        let added: Vec<&Added> = asked.iter().filter_map(|a| a.as_ref().ok()).collect();
        let (key, title) = match by {
            Some(by) => self.group_sql(call, ty, by, &joins)?,
            None => ("NULL::jsonb".to_string(), "NULL::jsonb".to_string()),
        };
        let select: String = added.iter().enumerate().map(|(i, a)| a.select(i)).collect();
        let sums: String = added.iter().enumerate().map(|(i, a)| format!(", {} AS j{i}", a.sum(i, !page.0))).collect();
        let order = match (sort, by) {
            (Some(sort), _) if let Some(i) = added.iter().position(|a| a.path == sort) => format!("o{i} DESC NULLS LAST, n DESC, k::text"),
            // Months read from the newest back.
            (_, Some(by)) if by.month => "k::text DESC NULLS LAST".to_string(),
            _ => "n DESC, k::text".to_string(),
        };
        let orders: String = added.iter().enumerate().map(|(i, a)| format!(", {} AS o{i}", a.order(i))).collect();
        let grouped = if page.0 { "GROUP BY GROUPING SETS ((), (k))" } else { "" };
        let whole = if page.0 { "GROUPING(k) = 1" } else { "TRUE" };
        let k = if page.0 { "k" } else { "NULL::jsonb AS k" };
        let shown = if only.is_some() { "COALESCE(k::text, '') = ANY($1)".to_string() } else { format!("at > {} AND at <= {}", page.2, page.2 + page.1) };
        let sql = format!(
            "WITH s AS MATERIALIZED (SELECT {key} AS k, {title} AS t{select} FROM {target} r{joined} WHERE {wheres}),
                  g AS MATERIALIZED (SELECT {whole} AS whole, {k}, MIN(t::text)::jsonb AS t, count(*) AS n{sums}{orders} FROM s {grouped}),
                  p AS (SELECT *, row_number() OVER (PARTITION BY whole ORDER BY {order}) AS at, count(*) FILTER (WHERE NOT whole) OVER () AS groups FROM g)
             SELECT whole, k, t, n, groups{each} FROM p WHERE whole OR ({shown}) ORDER BY whole DESC, at",
            target = table(ty),
            joined = joins.sql(),
            each = (0..added.len()).map(|i| format!(", j{i}")).collect::<String>(),
        );
        let found = match only {
            Some(keys) => self.rows(&sql, &[&keys])?,
            None => self.rows(&sql, &[])?,
        };
        let mut out = Vec::new();
        for row in found {
            let mut at = 5;
            let columns = asked
                .iter()
                .map(|a| match a {
                    Ok(added) => {
                        at += 1;
                        in_order(&added.adds, row.get(at - 1))
                    }
                    Err(why) => why.clone(),
                })
                .collect();
            out.push(Summed { whole: row.get(0), key: row.get(1), title: row.get(2), count: row.get(3), groups: row.get(4), columns });
        }
        Ok(out)
    }

    /// The condition that picks the set out, as `query` would.
    fn set_sql(&mut self, call: &mut Call<'_>, ty: &str, args: &Value, joins: &Joins) -> Result<String, Refusal> {
        let mut wheres = vec![format!("r._level <= {}", call.actor.clearance.level)];
        wheres.extend(self.set_wheres(call, ty, args)?);
        if let Some(filter) = optional_string(args, "filter") {
            wheres.push(self.joined_filter(call, ty, filter, joins)?);
        }
        Ok(wheres.join(" AND "))
    }

    /// How many of the set's records each open signal is on, the worst first, for the whole set, under no key, and for
    /// each of its groups.
    fn signals_in(&mut self, call: &mut Call<'_>, ty: &str, args: &Value, by: Option<&Grouping>) -> Result<HashMap<String, Vec<Value>>, Refusal> {
        let joins = Joins::default();
        let wheres = self.set_sql(call, ty, args, &joins)?;
        let key = match by {
            Some(by) => self.group_sql(call, ty, by, &joins)?.0,
            None => "NULL::jsonb".to_string(),
        };
        let open = self.signals_sql(call, ty)?;
        let (group, sets) = if by.is_some() { ("s.k", ", (s.k, s.rule, s.severity)") } else { ("NULL::jsonb", "") };
        let rows = self.rows(
            &format!(
                "WITH o AS MATERIALIZED (SELECT DISTINCT r._id AS id, f.rule, f.severity {open}),
                      s AS MATERIALIZED (SELECT o.id, o.rule, o.severity, {key} AS k FROM {target} r{joined} JOIN o ON o.id = r._id WHERE {wheres})
                 SELECT GROUPING(s.rule) = 0 AND {whole}, {group}, s.rule, s.severity, count(DISTINCT s.id)
                 FROM s GROUP BY GROUPING SETS ((s.rule, s.severity){sets}) ORDER BY {WORST}, 5 DESC, s.rule",
                target = table(ty),
                joined = joins.sql(),
                whole = if by.is_some() { "GROUPING(s.k) = 1" } else { "TRUE" },
            ),
            &[],
        )?;
        let mut found: HashMap<String, Vec<Value>> = HashMap::new();
        for row in &rows {
            let key = if row.get(0) { WHOLE.to_string() } else { key_text(&row.get(1)) };
            found.entry(key).or_default().push(json!({ "rule": row.get::<_, String>(2), "severity": row.get::<_, Option<String>>(3), "count": row.get::<_, i64>(4) }));
        }
        Ok(found)
    }

    /// How one column is added up, or what's said in its place: that it's withheld, or that it holds nothing that adds up.
    fn added(&self, call: &mut Call<'_>, ty: &str, path: &str, joins: &Joins) -> Result<Result<Added, Value>, Refusal> {
        let checked = self.check(ty, path)?;
        if !self.covers(call.actor, ty, &checked.reads) {
            call.withheld.push(format!("{ty}.{path}"));
            return Ok(Err(withheld()));
        }
        let adds = match &checked.ty {
            Ty::Int | Ty::Dec => Adds::Number,
            Ty::Money => Adds::Money { currency: String::new() },
            Ty::Date | Ty::Timestamp => Adds::Dates,
            Ty::Enum(values) if values.len() <= MOST_CHOICES => Adds::Choice(values.clone()),
            Ty::Bool => Adds::YesNo,
            Ty::Enum(_) | Ty::Str | Ty::Rec(_) => Adds::Different,
            _ => return Ok(Err(Value::Null)),
        };
        let value = self.joined(call, ty, joins).translate(path).map_err(cant_translate)?;
        let adds = match (&value, adds) {
            (V::List(_) | V::Null, _) => return Ok(Err(Value::Null)),
            (V::Money { currency, .. }, _) => Adds::Money { currency: currency.clone() },
            (_, adds) => adds,
        };
        let hidden = reach_sql(&self.compiled.ontology, call.actor.clearance.level, &call.hidden, Self::root(ty, "r"), path, &self.next).map_err(cant_translate)?;
        Ok(Ok(Added { path: path.to_string(), adds, value: single_column(&value).map_err(cant_translate)?, hidden }))
    }
}

/// A group's key as the text its rows are matched by.
fn key_text(key: &Option<Value>) -> String {
    key.as_ref().map(Value::to_string).unwrap_or_default()
}

/// A choice's counts as a list, the most first and none of them zero. Everything else as it came.
fn in_order(adds: &Adds, mut column: Value) -> Value {
    let Adds::Choice(values) = adds else { return column };
    let mut counts: Vec<(&String, i64)> = values.iter().map(|v| (v, column["counts"][v].as_i64().unwrap_or(0))).filter(|(_, n)| *n > 0).collect();
    counts.sort_by_key(|(_, n)| -n);
    column["counts"] = counts.into_iter().map(|(value, count)| json!({ "value": value, "count": count })).collect();
    column
}

/// The tools this answers, as the toolkit lists and runs them (see `crate::tools::Tool`).
pub(crate) const TOOLS: &[Tool] = &[Tool::unlisted("totals", |e, c, a| e.totals(c, a))];
