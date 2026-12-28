//! Value: what agents achieved, measured rather than claimed. `value` gives one of
//! the model's measures three ways, each a number the reader can open:
//!
//! - **A baseline from before Sepia:** the measure over the records the source dates before Sepia first read it, by the
//!   source's own date (the one the measure goes over time by, as in Analyse), against the same measure since.
//! - **A holdout:** for each agent with one, the measure over the records it worked and over those it left alone,
//!   chosen at random when it first met each one (`agents::held_out`). The difference is its effect.
//! - **What's at stake:** a flag rule's `value:`, summed over each group, where the rule says one.
//!
//! Every figure is worked out at the reader's clearance, as Analyse works out a measure: a record they can't read isn't
//! counted, in a group, the baseline or a sum, and nor is a holdout row whose signal they couldn't see. Each figure says
//! the read that gives it again, and carries its records, so it opens as a set.

use super::analysis::{Cell, day_text};
use super::*;
use crate::queue::money;
use std::collections::{BTreeMap, HashMap};

/// How many records one figure carries to open as a set. Past it, it says there are more.
const MOST_CARRIED: usize = 500;

/// How far before Sepia's first read the baseline looks.
const BASELINE_DAYS: i64 = 365;

/// An agent with a holdout, or with items chosen under one it had.
struct Held {
    agent: String,
    share: Option<f64>,
    measure: Option<String>,
}

impl<'a> Engine<'a> {
    /// What's at stake on each of these records under a flag rule's `value`, as the reader may read it. `ids` are only
    /// records whose signal under this rule the reader sees, which may be through the path that explains it rather than
    /// the whole rule, so each caller passes those and no others. A value is read only where the reader may read
    /// everything it reads, and never through a link into a record they can't read. A record whose value they can't
    /// read has none here, so it's never shown, summed or ranked by for them.
    pub(crate) fn rule_values(&mut self, call: &mut Call<'_>, ty: &str, rule: &str, ids: &[String]) -> Result<HashMap<String, Value>, Refusal> {
        let Some(expression) = self.object_type(ty).and_then(|t| t.rules.get(rule)).filter(|r| r.kind == "flag").and_then(|r| r.value.clone()) else {
            return Ok(HashMap::new());
        };
        if ids.is_empty() {
            return Ok(HashMap::new());
        }
        let column = self.column(call, ty, "r", "value", &expression, true)?;
        let select = Self::select_list(std::slice::from_ref(&column));
        if select.is_empty() {
            return Ok(HashMap::new());
        }
        let level = call.actor.clearance.level as i32;
        let rows = self.rows(&format!("SELECT r._id, {} FROM {} r WHERE r._id = ANY($1) AND r._level <= $2", select.join(", "), table(ty)), &[&ids, &level])?;
        let mut out = HashMap::new();
        for row in &rows {
            let id: String = row.get(0);
            let object = format!("{ty}/{id}");
            let mut values = Self::read_columns(call, &object, std::slice::from_ref(&column), row, 1)?;
            if let Some(value) = values.remove("value").filter(|v| !v.is_null() && v.get("withheld").is_none()) {
                out.insert(id, value);
            }
        }
        Ok(out)
    }

    /// The agents with a holdout, or with items chosen under one they had, one or all.
    fn held(&mut self, agent: Option<&str>) -> Result<Vec<Held>, Refusal> {
        let rows = self.rows(
            "SELECT a.id, a.holdout FROM sepia.agents a JOIN sepia.actors x ON x.id = a.id
             WHERE x.disabled_at IS NULL AND ($1::text IS NULL OR a.id = $1)
               AND (a.holdout IS NOT NULL OR EXISTS (SELECT 1 FROM sepia.holdouts h WHERE h.agent = a.id))
             ORDER BY a.id",
            &[&agent],
        )?;
        Ok(rows
            .iter()
            .map(|r| {
                let holdout = crate::agents::Holdout::stored(r.get(1));
                Held { agent: r.get(0), share: holdout.as_ref().map(|h| h.share), measure: holdout.and_then(|h| h.measure) }
            })
            .collect())
    }

    /// The condition, on a record `r` of `ty`, that an agent's holdout chose it and the reader may know: the row's own
    /// need is covered, and a row about a signal is about one the reader could see, from a rule whose reads they may
    /// read, not reaching into a record above them.
    fn chosen_sql(&mut self, call: &mut Call<'_>, ty: &str, agent: &str) -> Result<String, Refusal> {
        let (readable, hidden) = self.rule_reach(call, ty)?;
        let level = call.actor.clearance.level;
        let held: Vec<String> = call.actor.clearance.compartments.iter().map(|c| text(c)).collect();
        let rules: Vec<String> = readable.iter().map(|r| text(r)).collect();
        Ok(format!(
            "SELECT h.id, h.held_out, h.chosen_at FROM sepia.holdouts h LEFT JOIN sepia.flags f ON f.id = h.flag_id
             WHERE h.agent = {agent} AND h.object_type = {ty} AND h.object_id = r._id
               AND h.level <= {level} AND h.compartments <@ ARRAY[{held}]::text[]
               AND (h.flag_id IS NULL OR (f.id IS NOT NULL AND f.rule = ANY(ARRAY[{rules}]::text[]){hidden}))",
            agent = text(agent),
            ty = text(ty),
            held = held.join(", "),
            rules = rules.join(", "),
        ))
    }

    /// The records of each group, and when the first of them was chosen.
    fn group_records(&mut self, wheres: &str, key_sql: &str, ty: &str, chosen: &str) -> Result<HashMap<bool, (Vec<String>, Option<String>)>, Refusal> {
        let rows = self.rows(
            &format!(
                "SELECT k, array_agg(id ORDER BY id), min(at)::text FROM (
                     SELECT r._id AS id, ({key_sql})::boolean AS k, (SELECT min(c.chosen_at) FROM ({chosen}) c) AS at FROM {target} r WHERE {wheres}
                 ) m GROUP BY k",
                target = table(ty),
            ),
            &[],
        )?;
        Ok(rows.iter().filter_map(|r| r.get::<_, Option<bool>>(0).map(|k| (k, (r.get::<_, Vec<String>>(1), r.get::<_, Option<String>>(2))))).collect())
    }

    /// One of the model's measures against a baseline from before Sepia, and against each agent's holdout, every figure
    /// at the reader's clearance with the records it was worked out over. `measure` is Type.function, or left out for
    /// each agent's own. `agent` narrows it to one agent.
    pub(super) fn value(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        let only_agent = optional_string(args, "agent").filter(|a| !a.trim().is_empty());
        let given = optional_string(args, "measure").filter(|m| !m.trim().is_empty()).map(str::to_string);
        let held = self.held(only_agent)?;
        if only_agent.is_some() && held.is_empty() {
            return Err(Refusal::new("no_holdout", "That agent has no holdout, so there's nothing to compare it with.", "Give it a holdout in Agents: a share of its items it leaves alone."));
        }
        // The measures asked about, each with the agents measured by it.
        let mut by_measure: BTreeMap<String, Vec<&Held>> = BTreeMap::new();
        if let Some(measure) = &given {
            by_measure.insert(measure.clone(), held.iter().collect());
        } else {
            for h in &held {
                if let Some(measure) = &h.measure {
                    by_measure.entry(measure.clone()).or_default().push(h);
                }
            }
        }
        let mut measures = Vec::new();
        for (name, agents) in by_measure {
            // An agent's own measure on a type the reader can't read is left out, uncounted.
            if let Some(entry) = self.value_of(call, &name, &agents, given.is_some())? {
                measures.push(entry);
            }
        }
        let mut out = json!({ "counts_only_what_you_may_read": true, "measures": measures });
        if given.is_none() {
            let unmeasured: Vec<&str> = held.iter().filter(|h| h.measure.is_none()).map(|h| h.agent.as_str()).collect();
            if !unmeasured.is_empty() {
                out["agents_without_a_measure"] = json!(unmeasured);
            }
        }
        Ok(out)
    }

    fn value_of(&mut self, call: &mut Call<'_>, name: &str, agents: &[&Held], asked: bool) -> Result<Option<Value>, Refusal> {
        let unknown = || Refusal::new("unknown_metric", format!("There's no measure `{name}` that you can read."), "Name it as Type.function. `measures` lists them.");
        let (ty, function) = name.split_once('.').ok_or_else(unknown)?;
        if !self.can_read_type(call.actor, ty) {
            // Asked about, it's refused like one that isn't there. An agent's own, it's left out, so a type above the
            // reader isn't named or counted.
            if asked {
                return Err(unknown());
            }
            return Ok(None);
        }
        let mut out = json!({ "measure": name, "type": ty });
        let Some(f) = self.measure_function(call, ty, function)? else {
            call.withheld.push(name.to_string());
            out["withheld"] = json!(true);
            out["needs"] = self.needs(ty, function);
            return Ok(Some(out));
        };
        out["meaning"] = json!(f.meaning);
        out["returns"] = json!(f.returns);
        if let Some(unit) = &f.unit {
            out["unit"] = json!(unit);
        }
        let level = call.actor.clearance.level;
        let readable = format!("r._level <= {level}");
        let empty = Cell { value: self.measure_of_nothing(call, ty, &f)?, count: 0 };
        let figure = |c: &Cell, read: Value| json!({ "value": c.value, "count": c.count, "read": read });

        // The baseline: by the source's own date, before Sepia first read it, against since.
        let dates = self.dates_of(call, ty);
        let dated_by = self.dated_by_default(ty, &f.expression, &dates);
        out["dated_by"] = json!(dated_by);
        let first_read: Option<i64> = self.rows("SELECT ((min(started_at) AT TIME ZONE 'UTC')::date - DATE '1970-01-01')::bigint FROM sepia.syncs WHERE stats->>'applied_on_publish' IS NULL", &[])?[0].get(0);
        match (&dated_by, first_read) {
            (Some(dated), Some(start)) => {
                let today = self.today()?;
                let joins = Joins::default();
                let date = self.joined(call, ty, &joins).translate(dated).map_err(cant_translate)?;
                let date = format!("(({})::date)", single_column(&date).map_err(cant_translate)?);
                let spans = [("before", start - BASELINE_DAYS, start), ("since", start, today + 1)];
                let tag = format!(
                    "(CASE WHEN {date} >= DATE '{b0}' AND {date} < DATE '{b1}' THEN '\"before\"'::jsonb WHEN {date} >= DATE '{s0}' AND {date} < DATE '{s1}' THEN '\"since\"'::jsonb END)",
                    b0 = day_text(spans[0].1),
                    b1 = day_text(spans[0].2),
                    s0 = day_text(spans[1].1),
                    s1 = day_text(spans[1].2),
                );
                let cells = self.measure_groups(call, ty, &f, &joins.sql(), &format!("{readable} AND {tag} IS NOT NULL"), &tag, "NULL::jsonb", 3)?;
                let mut baseline = json!({ "sepia_since": day_text(start) });
                for (key, from, to) in spans {
                    let cell = cells.iter().find(|(k, _, _)| k == key).map(|(_, _, c)| c).unwrap_or(&empty);
                    let (from, to) = (day_text(from), day_text(to));
                    let mut shown = figure(cell, json!({ "tool": "value", "args": { "measure": name }, "part": format!("baseline.{key}") }));
                    shown["from"] = json!(from);
                    shown["to"] = json!(to);
                    // The same records, as a condition Explore reads again.
                    shown["set"] = json!(format!("{dated} >= date(\"{from}\") && {dated} < date(\"{to}\")"));
                    baseline[key] = shown;
                }
                out["baseline"] = baseline;
            }
            (None, _) => out["baseline"] = json!({ "undated": true }),
            (Some(_), None) => out["baseline"] = json!({ "not_read_yet": true }),
        }

        // Each agent's holdout: what it worked against what it left alone.
        let mut measured = Vec::new();
        for held in agents {
            let chosen = self.chosen_sql(call, ty, &held.agent)?;
            let wheres = format!("{readable} AND EXISTS ({chosen})");
            let key_sql = format!("(SELECT to_jsonb(c.held_out) FROM ({chosen}) c ORDER BY c.id LIMIT 1)");
            let cells = self.measure_groups(call, ty, &f, "", &wheres, &key_sql, "NULL::jsonb", 3)?;
            let records = self.group_records(&wheres, &key_sql, ty, &chosen)?;
            let mut entry = json!({ "agent": held.agent, "share": held.share });
            if held.share.is_none() {
                entry["ended"] = json!(true);
            }
            let mut since: Option<String> = None;
            let mut numbers = [None, None];
            for (i, (key, part)) in [(false, "worked"), (true, "held_out")].into_iter().enumerate() {
                let cell = cells.iter().find(|(k, _, _)| k == &json!(key)).map(|(_, _, c)| c).unwrap_or(&empty);
                numbers[i] = sepia_actions::flags::as_number(&cell.value);
                let mut shown = figure(cell, json!({ "tool": "value", "args": { "measure": name, "agent": held.agent }, "part": part }));
                let (ids, first) = records.get(&key).cloned().unwrap_or_default();
                if let Some(first) = first
                    && since.as_ref().is_none_or(|s| &first < s)
                {
                    since = Some(first);
                }
                shown["at_stake"] = self.at_stake(call, ty, &held.agent, &ids)?;
                shown["more"] = json!(ids.len() > MOST_CARRIED);
                shown["ids"] = json!(ids.iter().take(MOST_CARRIED).collect::<Vec<_>>());
                entry[part] = shown;
            }
            entry["since"] = json!(since);
            if let [Some(worked), Some(left)] = numbers {
                entry["effect"] = json!(((worked - left) * 100.0).round() / 100.0);
            }
            measured.push(entry);
        }
        out["agents"] = json!(measured);
        Ok(Some(out))
    }

    /// What's at stake on these records, under the `value` of the rules whose signals the agent met them by: summed for
    /// each rule, a number or money in each currency, over only the values the reader may read. Each rule counts only the
    /// records the agent met by a signal of that rule the reader sees.
    fn at_stake(&mut self, call: &mut Call<'_>, ty: &str, agent: &str, ids: &[String]) -> Result<Value, Refusal> {
        if ids.is_empty() {
            return Ok(Value::Null);
        }
        let chosen = self.chosen_sql(call, ty, agent)?;
        let by_rule: Vec<(String, Vec<String>)> = self
            .rows(
                &format!(
                    "SELECT met.rule, array_agg(DISTINCT r._id ORDER BY r._id) FROM {target} r
                     CROSS JOIN LATERAL ({chosen}) c
                     JOIN sepia.holdouts held ON held.id = c.id
                     JOIN sepia.flags met ON met.id = held.flag_id
                     WHERE r._id = ANY($1) AND met.kind = 'rule'
                     GROUP BY 1 ORDER BY 1",
                    target = table(ty),
                ),
                &[&ids],
            )?
            .iter()
            .map(|r| (r.get(0), r.get(1)))
            .collect();
        let mut out = Vec::new();
        for (rule, ids) in by_rule {
            let values = self.rule_values(call, ty, &rule, &ids)?;
            if values.is_empty() {
                continue;
            }
            out.push(json!({ "rule": format!("{ty}.{rule}"), "total": summed(values.values()), "records": values.len() }));
        }
        Ok(if out.is_empty() { Value::Null } else { json!(out) })
    }
}

/// Values added up: numbers as one number, and money in each currency on its own, since two currencies can't be
/// added. A value that's neither isn't counted.
pub(crate) fn summed<'v>(values: impl Iterator<Item = &'v Value>) -> Value {
    let mut number = None::<f64>;
    let mut by_currency: BTreeMap<String, f64> = BTreeMap::new();
    for v in values {
        if let Some((amount, currency)) = money(v) {
            *by_currency.entry(currency).or_default() += amount;
        } else if let Some(n) = v.as_f64() {
            number = Some(number.unwrap_or(0.0) + n);
        }
    }
    let round = |n: f64| (n * 100.0).round() / 100.0;
    if by_currency.is_empty() {
        return number.map(|n| json!(round(n))).unwrap_or(Value::Null);
    }
    json!(by_currency.into_iter().map(|(currency, amount)| json!({ "amount": round(amount), "currency": currency })).collect::<Vec<_>>())
}

/// The tools this answers, as the toolkit lists and runs them (see `crate::tools::Tool`).
pub(crate) const TOOLS: &[Tool] = &[
    Tool::unlisted("value", |e, c, a| e.value(c, a)),
];
