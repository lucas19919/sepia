//! Explore's own reads. `spread` says how a set's values spread, property by property, so a person narrows a set by
//! clicking rather than writing a condition. `counts` says how many records and open signals there are of each type, all at
//! once. `lately` is what the person opened lately and the sets they carried in. Each is read again at whoever asks, the
//! same way `query` does, so nothing hidden is ever counted.

use super::*;

/// How many values of one property a spread shows before it says how many more there are.
const TOP: i64 = 5;
const MOST_TOP: i64 = 50;
/// How many properties a spread looks at when it isn't told which.
const MOST_SPREADS: usize = 8;
/// How many ranges a number or a date is cut into, at most.
const RANGES: f64 = 4.0;
/// A whole number with this many different values or fewer is shown value by value, not in ranges.
const FEW_VALUES: i64 = 12;
/// How far back `lately` looks in a person's own calls, in days and in calls that opened something.
const LATELY_DAYS: i64 = 30;
const LATELY_CALLS: i64 = 200;
const LATELY_RECORDS: i64 = 8;
const LATELY_SETS: i64 = 12;

/// How a property's values are counted.
enum Shape {
    /// One bar for each value: yes or no, a choice, a name, or a linked record.
    Values,
    /// Ranges of a number or a date.
    Ranges { date: bool, whole: bool },
}

fn shape_of(ty: &Ty) -> Option<Shape> {
    match ty {
        Ty::Bool | Ty::Enum(_) | Ty::Str | Ty::Rec(_) => Some(Shape::Values),
        Ty::Int => Some(Shape::Ranges { date: false, whole: true }),
        Ty::Dec => Some(Shape::Ranges { date: false, whole: false }),
        Ty::Date => Some(Shape::Ranges { date: true, whole: true }),
        _ => None,
    }
}

/// A step that cuts `low..=high` into at most `RANGES` ranges with round edges: 1, 2 or 5 times a power of ten.
pub(super) fn round_step(low: f64, high: f64, whole: bool) -> f64 {
    let rough = ((high - low) / RANGES).max(if whole { 1.0 } else { f64::MIN_POSITIVE });
    let power = 10f64.powf(rough.log10().floor());
    let step = [1.0, 2.0, 5.0, 10.0].iter().map(|m| m * power).find(|s| *s >= rough).unwrap_or(10.0 * power);
    if whole { step.ceil().max(1.0) } else { step }
}

impl<'a> Engine<'a> {
    /// How many records there are of each type the actor may read, Sepia's own among them, and on how many records each
    /// flag rule's signal is open. The signals are the ones Sepia keeps, under the same conditions as `flags`: working
    /// a rule out again for every record can take many seconds.
    pub(super) fn counts(&mut self, call: &mut Call<'_>, _args: &Value) -> Result<Value, Refusal> {
        let compiled = self.compiled;
        let level = call.actor.clearance.level;
        let types: Vec<_> = compiled.ontology.object_types.iter().filter(|(ty, _)| self.can_read_type(call.actor, ty)).collect();
        let each: Vec<String> = types.iter().map(|(ty, _)| format!("(SELECT count(*) FROM {} r WHERE r._level <= {level})", table(ty))).collect();
        let totals: Vec<i64> = self.rows(&format!("SELECT ARRAY[{}]::bigint[]", each.join(", ")), &[])?[0].get(0);
        let mut counted: Map<String, Value> = types.iter().zip(totals).map(|((ty, _), total)| (ty.to_string(), json!(total))).collect();
        let mut owns = own::Owns::default();
        for name in self.own_type_names(call) {
            counted.insert(name.to_string(), self.own_total(call, &mut owns, name)?);
        }

        let mut signals = Vec::new();
        for (ty, t) in types {
            if !t.rules.values().any(|r| r.kind == "flag") {
                continue;
            }
            let open = self.signals_sql(call, ty)?;
            for row in &self.rows(&format!("SELECT f.rule, count(DISTINCT r._id) {open} GROUP BY 1 ORDER BY 2 DESC, 1"), &[])? {
                signals.push(json!({ "type": ty, "rule": row.get::<_, String>(0), "total": row.get::<_, i64>(1) }));
            }
        }
        Ok(json!({ "types": counted, "signals": signals, "counts_only_what_you_may_read": true }))
    }

    /// How the values of a set's properties spread. The set is picked out the way `query` picks one, `by` names the
    /// properties, functions or `one` links to count by, and each gives the values or ranges that hold the most
    /// records. Only records the actor may read are counted, a property they can't read is withheld, and a record whose
    /// value lies in a record they can't read is counted as withheld, never as empty. `find` keeps only the values with
    /// those words in them, and `weigh` names a number or an amount, whose sum then puts the values in order.
    pub(super) fn spread(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        let ty = string_arg(args, "type")?;
        self.readable_type(call, ty)?;
        let top = args.get("top").and_then(Value::as_i64).unwrap_or(TOP).clamp(1, MOST_TOP);
        let by: Vec<String> = match args.get("by").and_then(Value::as_array) {
            Some(list) => list.iter().filter_map(Value::as_str).map(str::to_string).take(MOST_SPREADS * 2).collect(),
            None => self.spread_choices(call, ty),
        };
        let mut wheres = vec![format!("r._level <= {}", call.actor.clearance.level)];
        wheres.extend(self.set_wheres(call, ty, args)?);
        // The set as each question reads it: whole, so the links it follows are joined.
        let filter = optional_string(args, "filter");
        let set = |e: &Self, call: &Call<'_>, joins: &Joins| -> Result<String, Refusal> {
            let mut wheres = wheres.clone();
            if let Some(filter) = filter {
                wheres.push(e.joined_filter(call, ty, filter, joins)?);
            }
            Ok(wheres.join(" AND "))
        };
        let target = table(ty);
        let joins = Joins::default();
        let picked = set(self, call, &joins)?;
        let total: i64 = self.rows(&format!("SELECT count(*) FROM {target} r{} WHERE {picked}", joins.sql()), &[])?[0].get(0);
        let weigh = optional_string(args, "weigh");
        if let Some(weigh) = weigh
            && !matches!(self.usable(call, ty, weigh, "weigh")?.ty, Ty::Int | Ty::Dec | Ty::Money)
        {
            return Err(Refusal::new("cant_weigh", format!("`{weigh}` isn't a number or an amount."), "Weigh values by a number or an amount."));
        }
        let find = optional_string(args, "find").map(str::trim).filter(|f| !f.is_empty());
        let mut spreads = Vec::new();
        for path in by {
            let checked = match self.check(ty, &path) {
                Ok(checked) => checked,
                Err(refusal) => return Err(refusal),
            };
            if !self.covers(call.actor, ty, &checked.reads) {
                call.withheld.push(format!("{ty}.{path}"));
                spreads.push(json!({ "by": path, "withheld": true }));
                continue;
            }
            // Money comes in currencies that can't be added, and text and lists don't fall into a few values, so they're
            // passed over, saying why.
            let Some(shape) = shape_of(&checked.ty) else {
                spreads.push(json!({ "by": path, "cant_spread": "It can't be counted by value. Count by a yes or no, a choice, a name, a number, a date or a `one` link." }));
                continue;
            };
            let root = Self::root(ty, "r");
            let joins = Joins::default();
            let wheres = set(self, call, &joins)?;
            let value = self.joined(call, ty, &joins).translate(&path).map_err(cant_translate)?;
            let level = call.actor.clearance.level;
            let hidden = reach_sql(&self.compiled.ontology, level, &call.hidden, root, &path, &self.next).map_err(cant_translate)?.unwrap_or_else(|| "FALSE".into());
            let spread = match shape {
                Shape::Values => {
                    let title = match &checked.ty {
                        Ty::Rec(linked) => self.object_type(linked).map(|g| format!("{path}.{}", g.title)),
                        _ => None,
                    };
                    let title = title.and_then(|text| self.title_for_group(call, ty, &text, &joins));
                    let untrusted_key = self.is_untrusted(&checked);
                    let weight = match weigh.map(|w| self.joined(call, ty, &joins).translate(w)).transpose().map_err(cant_translate)? {
                        Some(V::Money { amount, currency }) => (amount, currency),
                        Some(number) => (single_column(&number).map_err(cant_translate)?, "NULL::text".to_string()),
                        None => ("NULL::numeric".to_string(), "NULL::text".to_string()),
                    };
                    let from = format!("{target} r{}", joins.sql());
                    self.spread_values(call, &from, &wheres, &path, &value, &hidden, title, untrusted_key, top, find, weight)?
                }
                Shape::Ranges { date, whole } => self.spread_ranges(&format!("{target} r{}", joins.sql()), &wheres, &path, &value, &hidden, date, whole)?,
            };
            spreads.push(spread);
        }
        Ok(json!({ "type": ty, "total": total, "spreads": spreads, "counts_only_what_you_may_read": true }))
    }

    /// The properties a spread counts by when it isn't told: those that fall into a few values, the type's key
    /// properties, and its `one` links, as far as the actor may read them. Only stored values: a function is worked out
    /// for every record of the set, which can take long on a large one, so it's spread only when asked for by name.
    fn spread_choices(&self, call: &Call<'_>, ty: &str) -> Vec<String> {
        let t = self.object_type(ty).expect("the caller checked");
        let readable = |name: &str| call.actor.clearance.covers(&self.checker.member_need(ty, name));
        let mut chosen: Vec<String> = Vec::new();
        let mut add = |name: &str| {
            if readable(name) && !chosen.iter().any(|c| c == name) && chosen.len() < MOST_SPREADS {
                chosen.push(name.to_string());
            }
        };
        for (name, p) in &t.properties {
            if matches!(p.ty.as_str(), "enum" | "boolean") {
                add(name);
            }
        }
        for name in &t.key_properties {
            if t.properties.get(name).is_some_and(|p| matches!(p.ty.as_str(), "enum" | "boolean" | "integer" | "decimal" | "date")) {
                add(name);
            }
        }
        for (name, l) in &t.links {
            if l.cardinality == "one" && self.object_type(&l.to).is_some() && self.can_read_type(call.actor, &l.to) {
                add(name);
            }
        }
        chosen
    }

    #[allow(clippy::too_many_arguments)]
    fn spread_values(
        &mut self,
        call: &mut Call<'_>,
        from: &str,
        wheres: &str,
        path: &str,
        value: &V,
        hidden: &str,
        title: Option<(String, bool)>,
        untrusted_key: bool,
        top: i64,
        find: Option<&str>,
        (weight, currency): (String, String),
    ) -> Result<Value, Refusal> {
        if matches!(value, V::List(_)) {
            return Err(Refusal::new("cant_spread", format!("`{path}` gives a list, so it can't be counted by value."), "Count by one value for each record."));
        }
        let key = json_sql(value).map_err(cant_translate)?;
        let (title_sql, title_untrusted) = title.unwrap_or_else(|| ("NULL::jsonb".into(), false));
        // The words are only ever compared, never a pattern, and they're escaped for the string they sit in.
        let found = find.map_or("TRUE".to_string(), |find| {
            let asked = sepia_search::folded(&format!("'{}'", crate::text::clean(find).replace('\'', "''")));
            format!("position({asked} in {}) > 0", sepia_search::folded("(COALESCE(t, k) #>> '{}')"))
        });
        // Amounts in several currencies can't be added, so the values then go by how many records hold them.
        let rows = self.rows(
            &format!(
                "WITH s AS MATERIALIZED (SELECT CASE WHEN {hidden} THEN '{{\"withheld\": true}}'::jsonb ELSE {key} END AS k,
                                                CASE WHEN {hidden} THEN NULL ELSE {title_sql} END AS t,
                                                CASE WHEN {hidden} THEN NULL ELSE {weight} END AS w, {currency} AS c
                                         FROM {from} WHERE {wheres}),
                      one AS MATERIALIZED (SELECT min(c) AS c, count(DISTINCT c) < 2 AS adds FROM s WHERE w IS NOT NULL),
                      g AS MATERIALIZED (SELECT k, MIN(t::text)::jsonb AS t, count(*) AS n, CASE WHEN (SELECT adds FROM one) THEN sum(w) END AS w FROM s WHERE {found} GROUP BY k)
                 SELECT k, t, n, (SELECT count(*) FROM g), (SELECT sum(n)::bigint FROM g), to_jsonb(w), (SELECT c FROM one) FROM g
                 ORDER BY w DESC NULLS LAST, n DESC, k::text LIMIT {top}"
            ),
            &[],
        )?;
        let mut values = Vec::new();
        let (mut groups, mut all, mut shown) = (0i64, 0i64, 0i64);
        for row in &rows {
            groups = row.get(3);
            all = row.get(4);
            let key: Option<Value> = row.get(0);
            let count: i64 = row.get(2);
            shown += count;
            let key = key.unwrap_or(Value::Null);
            let mut entry = json!({ "count": count });
            if let Some(sum) = row.get::<_, Option<Value>>(5) {
                entry["sum"] = match row.get::<_, Option<String>>(6) {
                    Some(currency) => json!({ "amount": sum, "currency": currency }),
                    None => sum,
                };
            }
            if let (V::Rec { .. }, Some(object)) = (value, key.as_str()) {
                call.records.push(object.to_string());
            }
            entry["value"] = if untrusted_key && key.is_string() { untrusted(key) } else { key };
            if let Some(t) = row.get::<_, Option<Value>>(1) {
                entry["title"] = if title_untrusted { untrusted(t) } else { t };
            }
            values.push(entry);
        }
        let mut out = json!({ "by": path, "shape": "values", "values": values });
        if groups > values.len() as i64 {
            out["more"] = json!({ "values": groups - values.len() as i64, "count": all - shown });
        }
        Ok(out)
    }

    /// Ranges with round edges, each holding the records from its `from` up to, but not including, its `to`. A whole
    /// number with only a few values is shown value by value instead, each as a range of one.
    #[allow(clippy::too_many_arguments)]
    fn spread_ranges(&mut self, from: &str, wheres: &str, path: &str, value: &V, hidden: &str, date: bool, whole: bool) -> Result<Value, Refusal> {
        let column = single_column(value).map_err(cant_translate)?;
        // Dates are counted as days since 1970, so the same arithmetic serves both.
        let number = if date { format!("(({column})::date - DATE '1970-01-01')::float8") } else { format!("({column})::float8") };
        let base = format!("SELECT CASE WHEN {hidden} THEN NULL ELSE {number} END AS v, ({hidden}) AS h FROM {from} WHERE {wheres}");
        let stats = self.rows(
            &format!("WITH s AS MATERIALIZED ({base}) SELECT min(v), max(v), count(DISTINCT v), count(*) FILTER (WHERE v IS NULL AND NOT h), count(*) FILTER (WHERE h) FROM s"),
            &[],
        )?;
        let stats = &stats[0];
        let (low, high): (Option<f64>, Option<f64>) = (stats.get(0), stats.get(1));
        let (distinct, empty, withheld): (i64, i64, i64) = (stats.get(2), stats.get(3), stats.get(4));
        let shown = |n: f64| if date { json!(day_text(n)) } else if whole { json!(n as i64) } else { json!(n) };
        let mut ranges = Vec::new();
        if let (Some(low), Some(high)) = (low, high) {
            let edges: Vec<f64> = if whole && distinct <= FEW_VALUES && (high - low) < (FEW_VALUES as f64) * 4.0 && !date {
                // A handful of whole numbers, such as how many reminders went out, read best one by one.
                let found = self.rows(&format!("WITH s AS MATERIALIZED ({base}) SELECT DISTINCT v FROM s WHERE v IS NOT NULL ORDER BY v"), &[])?;
                let mut edges: Vec<f64> = found.iter().map(|r| r.get::<_, f64>(0)).collect();
                edges.push(high + 1.0);
                edges
            } else if low == high {
                // Every value is the same, as when a list is narrowed to one record: one range holds them all.
                vec![low, low + 1.0]
            } else {
                let step = round_step(low, high, whole);
                let start = (low / step).floor() * step;
                let n = ((high - start) / step).floor() as usize + 1;
                (0..=n).map(|i| start + step * i as f64).collect()
            };
            let cases: Vec<String> = edges.windows(2).enumerate().map(|(i, w)| format!("WHEN v >= {} AND v < {} THEN {i}", w[0], w[1])).collect();
            let counted = self.rows(&format!("WITH s AS MATERIALIZED ({base}) SELECT CASE {} END AS b, count(*) FROM s WHERE v IS NOT NULL GROUP BY b ORDER BY b", cases.join(" ")), &[])?;
            for row in counted {
                let Some(at) = row.get::<_, Option<i32>>(0) else { continue };
                let at = at as usize;
                ranges.push(json!({ "from": shown(edges[at]), "to": shown(edges[at + 1]), "count": row.get::<_, i64>(1) }));
            }
        }
        Ok(json!({ "by": path, "shape": "ranges", "date": date, "whole": whole, "ranges": ranges, "empty": empty, "withheld_count": withheld }))
    }

    /// What the person opened lately and the sets they carried into Explore, each read again now at their clearance. A
    /// record they can no longer read, and a set that no longer reads for them, is left out, the same as one that's
    /// gone. A set comes back as its definition and how many records it holds for them now, never as what it held when
    /// it was carried.
    pub(super) fn lately(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        let actor = call.actor.id.clone();
        // Only records the person opened themself, not what a model read for them. A record's page asks where it's
        // mentioned, and a sheet reads its links; a `read` alone may be of a link they only pointed at.
        let opened = self.rows(
            &format!(
                "SELECT a.args->>'object', max(a.at)::text FROM (
                     SELECT args, at FROM sepia.audit
                     WHERE actor_id = $1 AND at > now() - interval '{LATELY_DAYS} days' AND outcome = 'ok' AND via IS NULL AND args ? 'object'
                       AND (tool IN ('open', 'mentioned_in') OR (tool = 'read' AND args->'parts' ? 'links'))
                     ORDER BY at DESC LIMIT {LATELY_CALLS}) a
                 GROUP BY 1 ORDER BY max(a.at) DESC LIMIT {}",
                LATELY_RECORDS * 2
            ),
            &[&actor],
        )?;
        let opened: Vec<(String, String)> = opened.iter().filter_map(|row| Some((row.get::<_, Option<String>>(0)?, row.get(1)))).collect();
        let mut by_type: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for (ty, id) in opened.iter().filter_map(|(object, _)| object.split_once('/')) {
            by_type.entry(ty).or_default().push(id);
        }
        let mut now: BTreeMap<String, String> = BTreeMap::new();
        for (ty, ids) in by_type {
            now.extend(self.read_plainly(call, ty, &ids)?.into_iter().map(|(id, current)| (format!("{ty}/{id}"), format!("{ty}/{current}"))));
        }
        let shown: Vec<(&String, &String)> = opened.iter().filter_map(|(object, at)| Some((now.get(object)?, at))).take(LATELY_RECORDS as usize).collect();
        let objects: Vec<String> = shown.iter().map(|(object, _)| object.to_string()).collect();
        let titles = self.titles_by_object(call, &objects)?;
        let records: Vec<Value> = shown.iter().map(|(object, at)| json!({ "object": object, "title": titles.get(*object), "at": at })).collect();
        call.records.extend(objects);
        // Home shows only the records, and each set would be counted again for nothing.
        if args["records_only"] == json!(true) {
            return Ok(json!({ "records": records }));
        }
        let seen = self.rows(&format!("SELECT definition, came_from, at::text FROM sepia.sets_seen WHERE actor = $1 ORDER BY at DESC, id DESC LIMIT {LATELY_SETS}"), &[&actor])?;
        let mut sets = Vec::new();
        for row in seen {
            let (definition, came_from, at): (Value, Option<Value>, String) = (row.get(0), row.get(1), row.get(2));
            let Some(ty) = definition["type"].as_str().map(str::to_string) else { continue };
            if !self.can_read_type(call.actor, &ty) {
                continue;
            }
            let mut counting = definition.clone();
            counting["limit"] = json!(0);
            counting["fields"] = json!([]);
            // A set that no longer reads, such as one whose condition the person can't use now, is left out.
            let Ok(read) = self.query(call, &counting) else { continue };
            let mut from = came_from.unwrap_or(Value::Null);
            // Where it came from names a record only while the person may still read it.
            if let Some(object) = from["object"].as_str().map(str::to_string) {
                match self.visible(call, &object) {
                    Ok((oty, oid)) => {
                        let oty = oty.to_string();
                        from["title"] = self.title_of(call, &oty, &oid)?;
                    }
                    Err(_) => {
                        if let Some(f) = from.as_object_mut() {
                            f.remove("object");
                            f.remove("link");
                        }
                    }
                }
            }
            sets.push(json!({ "set": definition, "from": from, "at": at, "total": read["total"] }));
        }
        let analyses = self.analyses_lately(call)?;
        Ok(json!({ "records": records, "sets": sets, "analyses": analyses }))
    }

    /// The analyses the person opened lately, from their own calls: an analysis isn't kept, it lives in its address, and
    /// the screen sends how it built it as `ui`. One whose measure or question they can no longer read is left out.
    fn analyses_lately(&mut self, call: &mut Call<'_>) -> Result<Vec<Value>, Refusal> {
        let actor = call.actor.id.clone();
        let opened = self.rows(
            &format!(
                "SELECT a.args, max(a.at)::text FROM (SELECT tool, args, outcome, via, at FROM sepia.audit WHERE actor_id = $1 AND tool = 'analysis' AND at > now() - interval '{LATELY_DAYS} days' ORDER BY at DESC LIMIT {LATELY_CALLS}) a
                 WHERE a.outcome = 'ok' AND a.via IS NULL AND a.args ? 'ui' GROUP BY a.args->'ui', a.args ORDER BY max(a.at) DESC LIMIT {}",
                LATELY_RECORDS * 2
            ),
            &[&actor],
        )?;
        let mut analyses: Vec<Value> = Vec::new();
        for row in opened {
            let (args, at): (Value, String) = (row.get(0), row.get(1));
            if analyses.iter().any(|a| a["ui"] == args["ui"]) {
                continue;
            }
            let Some((ty, function)) = args["measure"].as_str().and_then(|m| m.split_once('.')) else { continue };
            if !self.can_read_type(call.actor, ty) || !matches!(self.measure_function(call, ty, function), Ok(Some(_))) {
                continue;
            }
            if self.analysis_question_withheld(call, ty, &args).unwrap_or(true) {
                continue;
            }
            analyses.push(json!({ "measure": args["measure"], "ui": args["ui"], "at": at }));
            if analyses.len() as i64 >= LATELY_RECORDS {
                break;
            }
        }
        Ok(analyses)
    }

    /// Notes that the person opened a set, so Explore's front page can show it under what they carried in or opened
    /// lately. Only its definition is kept, never its records or how many it held, so it's read again whenever it's
    /// shown, at whoever's clearance it is then.
    pub(super) fn seen(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        people_only(call)?;
        let set = args.get("set").filter(|s| s.is_object()).ok_or_else(|| Refusal::new("missing_argument", "Give the set, as `set`.", "Give `set` as a `query`'s definition."))?;
        let definition = set_definition(set)?;
        let ty = definition["type"].as_str().unwrap_or_default().to_string();
        self.readable_type(call, &ty)?;
        let from = args.get("from").filter(|f| f.is_object()).map(|f| {
            let kept: Map<String, Value> = f.as_object().into_iter().flatten().filter(|(k, v)| matches!(k.as_str(), "space" | "object" | "link") && v.is_string()).map(|(k, v)| (k.clone(), v.clone())).collect();
            Value::Object(kept)
        });
        if definition.to_string().len() + from.as_ref().map_or(0, |f| f.to_string().len()) > 8_000 {
            return Err(Refusal::new("too_long", "This set is too long to keep.", "Narrow it with fewer records named by id."));
        }
        let actor = call.actor.id.clone();
        self.client.execute("DELETE FROM sepia.sets_seen WHERE actor = $1 AND definition = $2", &[&actor, &definition])?;
        self.client.execute("INSERT INTO sepia.sets_seen (actor, definition, came_from) VALUES ($1, $2, $3)", &[&actor, &definition, &from])?;
        self.client.execute(
            &format!("DELETE FROM sepia.sets_seen WHERE actor = $1 AND id NOT IN (SELECT id FROM sepia.sets_seen WHERE actor = $1 ORDER BY at DESC, id DESC LIMIT {})", LATELY_SETS * 2),
            &[&actor],
        )?;
        Ok(json!({ "seen": true }))
    }
}

/// The parts of a `query` that pick a set's records out. Columns, sorting and paging aren't part of a set.
pub(super) fn set_definition(given: &Value) -> Result<Value, Refusal> {
    const PARTS: [&str; 6] = ["type", "filter", "via", "flagged", "text", "ids"];
    let kept: Map<String, Value> = given.as_object().into_iter().flatten().filter(|(k, v)| PARTS.contains(&k.as_str()) && !v.is_null()).map(|(k, v)| (k.clone(), v.clone())).collect();
    if kept.get("type").and_then(Value::as_str).is_none() {
        return Err(Refusal::new("bad_set", "A set needs a type.", "Give the type of its records."));
    }
    Ok(Value::Object(kept))
}

/// Only a person keeps lists and carries sets, because they're what a person sees.
pub(super) fn people_only(call: &Call<'_>) -> Result<(), Refusal> {
    if call.actor.kind == "person" && call.actor.via.is_none() {
        return Ok(());
    }
    Err(Refusal::new("people_only", "Only a person keeps lists and carries sets.", "Use `query` to read a set."))
}

/// The calendar date `days` after 1970-01-01, worked out without a date library.
fn day_text(days: f64) -> String {
    let days = days as i64;
    // From Howard Hinnant's days_from_civil, inverted.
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
    format!("{y:04}-{m:02}-{d:02}")
}

/// The tools this answers, as the toolkit lists and runs them (see `crate::tools::Tool`).
pub(crate) const TOOLS: &[Tool] = &[
    Tool::unlisted("counts", |e, c, a| e.counts(c, a)),
    Tool::unlisted("spread", |e, c, a| e.spread(c, a)),
    Tool::unlisted("lately", |e, c, a| e.lately(c, a)),
    Tool::unlisted("seen", |e, c, a| e.seen(c, a)),
];
