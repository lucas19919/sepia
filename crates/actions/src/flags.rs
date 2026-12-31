//! Which flags are open. There's one open flag per rule and record, however many times its condition is
//! checked, and it closes when the condition stops being true. An action checks the record it changed straight away,
//! because what depends on it through links can wait for the worker. The worker and a sync check only what the changes
//! since the last check could have moved, with the same outcome as checking everything.

use crate::{Problem, Run};
use postgres::GenericClient;
use postgres::types::Type;
use sepia_ontology::Compiled;
use sepia_ontology::check::{Checker, Need};
use sepia_query::{Joins, ListV, Mode, Translator, V, bool_sql, json_sql};
use sepia_schema::changes::{Changes, Mark};
use sepia_schema::table;
use serde_json::{Value, json};
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};

/// The built-in flag on a record whose newest source row failed a check.
pub const QUARANTINED: &str = "quarantined";

/// What that flag means, for whoever reads it.
pub const QUARANTINED_MEANING: &str = "A problem: this record's newest source row failed a check, so its values are from the last sync that passed. It closes once a good row arrives.";

/// Opens and closes rule flags, across every record, or just one. A rule that can't be worked out is named
/// in the result, and the others still run.
pub fn refresh<C: GenericClient>(client: &mut C, compiled: &Compiled, checker: &Checker<'_>, only: Option<(&str, &str)>) -> Result<Value, Problem> {
    let id = only.map(|(_, id)| [id.to_string()]);
    check(client, compiled, checker, only.map(|(ty, _)| ty).zip(id.as_ref().map(|id| id.as_slice())), None)
}

/// The same for some records, a type at a time.
pub fn refresh_records<C: GenericClient>(client: &mut C, compiled: &Compiled, checker: &Checker<'_>, records: impl IntoIterator<Item = (String, String)>) -> Result<(), Problem> {
    let mut by_type: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (ty, id) in records {
        by_type.entry(ty).or_default().push(id);
    }
    for (ty, ids) in &by_type {
        for ids in ids.chunks(MOST_EXPLAINED as usize) {
            check(client, compiled, checker, Some((ty.as_str(), ids)), None)?;
        }
    }
    Ok(())
}

/// Opens and closes the rule flags that the changes since `mark` could have moved, for a store whose flags were right
/// then: the same ones as [`refresh`] across every record would.
pub fn refresh_since<C: GenericClient>(client: &mut C, compiled: &Compiled, checker: &Checker<'_>, mark: &Mark) -> Result<Value, Problem> {
    let changes = Changes::since(client, mark)?;
    refresh_for(client, compiled, checker, Some(&changes))
}

/// The same for changes that were read already, or across every record without them.
pub fn refresh_for<C: GenericClient>(client: &mut C, compiled: &Compiled, checker: &Checker<'_>, changes: Option<&Changes>) -> Result<Value, Problem> {
    check(client, compiled, checker, None, changes)
}

/// The records a rule is checked on.
enum Due {
    Every,
    These(Vec<String>),
    Nothing,
}

/// The most records a rule is checked on one by one. Past that, every record is as quick.
const MOST_DUE: usize = 5_000;

/// Which records of `ty` a rule could now say something else about: those that changed in something it reads, and those
/// it reads such a record from, however many links away, found by following its links backwards from each change.
fn due<C: GenericClient>(client: &mut C, compiled: &Compiled, checker: &Checker<'_>, ty: &str, when: &str, condition: &str, changes: &Changes) -> Result<Due, Problem> {
    if changes.unsaid || condition.contains("CURRENT_TIMESTAMP") || (changes.another_day && condition.contains("CURRENT_DATE")) {
        return Ok(Due::Every);
    }
    let mut seen: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    // One a sync made with nothing in it has no line of its own.
    if let Some(sync) = changes.synced_since {
        let made = client.query_typed(&format!("SELECT _id FROM {} WHERE _first_sync > $1 LIMIT {}", table(ty), MOST_DUE + 1), &[(&sync, Type::INT8)])?;
        if made.len() > MOST_DUE {
            return Ok(Due::Every);
        }
        seen.insert(ty.to_string(), made.iter().map(|r| r.get(0)).collect());
    }
    let reads = crate::evidence::rule_reads(compiled, checker, ty, when);
    let reached = |other: &str| other == ty || reads.steps.iter().any(|s| s.to == other);
    // Whether a record is there at all is read by reaching it.
    let matters = |other: &str, property: &str| match property {
        "source_missing" | crate::DELETED => reached(other),
        _ => reads.members.contains(&(other.to_string(), property.to_string())),
    };
    let touched = reads.members.iter().any(|(other, name)| changes.has(other, name))
        || reads.steps.iter().any(|s| changes.has(&s.from_type, &format!("link:{}", s.link)))
        || compiled.ontology.object_types.keys().any(|other| reached(other) && ["source_missing", crate::DELETED].iter().any(|p| changes.has(other, p)));
    if touched {
        let Some(lines) = &changes.lines else { return Ok(Due::Every) };
        for line in lines {
            if let Some(link) = line.property.strip_prefix("link:") {
                for step in reads.steps.iter().filter(|s| s.from_type == line.ty && s.link == link) {
                    seen.entry(line.ty.clone()).or_default().insert(line.id.clone());
                    if let Some(far) = &line.far {
                        seen.entry(if step.forward { &step.to } else { &step.owner }.clone()).or_default().insert(far.clone());
                    }
                }
            } else if matters(&line.ty, &line.property) {
                seen.entry(line.ty.clone()).or_default().insert(line.id.clone());
            }
        }
    }
    let mut frontier = seen.clone();
    while !frontier.is_empty() {
        let mut next: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for step in &reads.steps {
            let Some(ids) = frontier.get(&step.to) else { continue };
            let ids: Vec<&String> = ids.iter().collect();
            let sql = if step.forward {
                "SELECT DISTINCT from_id FROM sepia.links WHERE from_type = $1 AND link = $2 AND to_type = $3 AND to_id = ANY($4)"
            } else {
                "SELECT DISTINCT to_id FROM sepia.links WHERE from_type = $1 AND link = $2 AND to_type = $3 AND from_id = ANY($4)"
            };
            let to_type = if step.forward { &step.to } else { &step.owner };
            for row in client.query_typed(sql, &[(&step.from_type, Type::TEXT), (&step.link, Type::TEXT), (to_type, Type::TEXT), (&ids, Type::TEXT_ARRAY)])? {
                let id: String = row.get(0);
                if !seen.get(&step.owner).is_some_and(|known| known.contains(&id)) {
                    next.entry(step.owner.clone()).or_default().insert(id);
                }
            }
        }
        for (other, ids) in &next {
            seen.entry(other.clone()).or_default().extend(ids.iter().cloned());
        }
        if seen.values().map(BTreeSet::len).sum::<usize>() > MOST_DUE {
            return Ok(Due::Every);
        }
        frontier = next;
    }
    Ok(match seen.remove(ty) {
        Some(ids) if !ids.is_empty() => Due::These(ids.into_iter().collect()),
        _ => Due::Nothing,
    })
}

/// Whether a threshold could be past its line now and not before, or the other way round. It's about groups of records,
/// so any change could move it, and so could the date or the time, where it reads them.
fn threshold_due(compiled: &Compiled, checker: &Checker<'_>, ty: &str, rule: &sepia_ontology::model::Rule, changes: &Changes) -> bool {
    if changes.unsaid || changes.another_day || changes.synced_since.is_some() || !changes.is_empty() {
        return true;
    }
    let measure = rule.measure.as_ref().and_then(|m| compiled.ontology.object_types.get(ty)?.functions.get(m)).map(|f| f.expression.as_str());
    let reads: BTreeSet<(String, String)> =
        [rule.filter.as_deref(), rule.by.as_deref(), measure].into_iter().flatten().flat_map(|e| crate::evidence::rule_reads(compiled, checker, ty, e).members).collect();
    let functions = reads.iter().filter_map(|(owner, name)| compiled.ontology.object_types.get(owner)?.functions.get(name)).map(|f| f.expression.as_str());
    [rule.filter.as_deref(), rule.by.as_deref(), measure].into_iter().flatten().chain(functions).any(|e| e.contains("now"))
}

fn check<C: GenericClient>(client: &mut C, compiled: &Compiled, checker: &Checker<'_>, only: Option<(&str, &[String])>, changes: Option<&Changes>) -> Result<Value, Problem> {
    let next = Cell::new(0);
    let (mut opened, mut closed) = (0i64, 0i64);
    let mut problems = Vec::new();
    for (ty, t) in &compiled.ontology.object_types {
        if only.is_some_and(|(wanted, _)| wanted != ty) {
            continue;
        }
        // Each rule that raises flags, and the one every type has: a record whose newest row failed a check.
        let mut rules: Vec<(&str, String, String, Need)> = vec![(QUARANTINED, "r._quarantined".to_string(), "medium".to_string(), checker.read_need(ty))];
        for (name, rule) in &t.rules {
            let Some(when) = rule.when.as_deref().filter(|_| rule.kind == "flag") else { continue };
            let root = V::Rec { ty: ty.clone(), id: "r._id".to_string(), alias: Some("r".to_string()) };
            let condition = Translator::new(&compiled.ontology, Mode::Full, Some(root), &next).translate(when).and_then(|v| bool_sql(&v));
            match condition {
                Ok(condition) => rules.push((name, condition, rule.severity.clone().unwrap_or_else(|| "low".to_string()), checker.member_need(ty, name))),
                Err(why) => problems.push(format!("{ty}.{name}: {why}")),
            }
        }
        // A threshold is about a group of records rather than one, so a change to one record waits for the next full
        // refresh to move it.
        if only.is_none() {
            for (name, rule) in t.rules.iter().filter(|(_, r)| r.kind == "threshold" && changes.is_none_or(|c| threshold_due(compiled, checker, ty, r, c))) {
                match threshold(client, compiled, checker, ty, name, rule, &next) {
                    Ok((o, c)) => {
                        opened += o;
                        closed += c;
                    }
                    Err(why) => problems.push(format!("{ty}.{name}: {why}")),
                }
            }
        }
        for (name, condition, severity, need) in &rules {
            let compartments: Vec<&str> = need.compartments.iter().map(String::as_str).collect();
            let when = t.rules.get(*name).and_then(|r| r.when.as_deref());
            // A row that fails its checks leaves no line in the history, and telling which have is quick.
            let due = match (only, changes, when) {
                (Some((_, ids)), _, _) => Due::These(ids.to_vec()),
                (None, Some(changes), Some(when)) if *name != QUARANTINED => due(client, compiled, checker, ty, when, condition, changes)?,
                _ => Due::Every,
            };
            // Checking every record of the type, the links the rule follows are joined.
            let joins = Joins::default();
            let every = match (&due, when) {
                (Due::Every, Some(when)) if *name != QUARANTINED => {
                    let root = V::Rec { ty: ty.clone(), id: "r._id".to_string(), alias: Some("r".to_string()) };
                    Translator::new(&compiled.ontology, Mode::Full, Some(root), &next).joining(&joins).translate(when).and_then(|v| bool_sql(&v)).ok()
                }
                _ => None,
            };
            let condition = every.as_ref().unwrap_or(condition);
            let (record, flag, ids) = match due {
                Due::Every => ("", "", Vec::new()),
                Due::These(ids) => (" AND r._id = ANY($6)", " AND f.object_id = ANY($6)", ids),
                Due::Nothing => {
                    // One opened earlier can still be waiting for its path.
                    if let Err(why) = explain_open(client, compiled, checker, ty, name, only) {
                        problems.push(format!("{ty}.{name}: its signals' paths weren't worked out: {why}"));
                    }
                    continue;
                }
            };
            let level = need.level as i32;
            let mut params: Vec<(&(dyn postgres::types::ToSql + Sync), Type)> =
                vec![(ty, Type::TEXT), (name, Type::TEXT), (severity, Type::TEXT), (&level, Type::INT4), (&compartments, Type::TEXT_ARRAY)];
            if !ids.is_empty() {
                params.push((&ids, Type::TEXT_ARRAY));
            }
            let row = client.query_typed_one(
                &format!(
                    "WITH now_open AS MATERIALIZED (SELECT r._id AS id FROM {target} r{joined} WHERE COALESCE({condition}, FALSE){record}),
                     closing AS (
                         UPDATE sepia.flags f SET closed_at = now()
                         WHERE f.kind = 'rule' AND f.closed_at IS NULL AND f.object_type = $1 AND f.rule = $2{flag}
                           AND NOT EXISTS (SELECT 1 FROM now_open n WHERE n.id = f.object_id)
                         RETURNING 1
                     ),
                     opening AS (
                         INSERT INTO sepia.flags (object_type, object_id, kind, rule, severity, level, compartments)
                         SELECT $1, n.id, 'rule', $2, $3, $4, $5 FROM now_open n
                         ON CONFLICT (object_type, object_id, rule) WHERE kind = 'rule' AND closed_at IS NULL DO NOTHING
                         RETURNING 1
                     )
                     SELECT (SELECT count(*) FROM opening), (SELECT count(*) FROM closing)",
                    target = table(ty),
                    joined = joins.sql(),
                ),
                &params,
            )?;
            opened += row.get::<_, i64>(0);
            closed += row.get::<_, i64>(1);
            if *name != QUARANTINED {
                if let Err(why) = explain_open(client, compiled, checker, ty, name, only) {
                    problems.push(format!("{ty}.{name}: its signals' paths weren't worked out: {why}"));
                }
            }
        }
    }
    // A rule that's gone from the model can't be checked any more, so its flags close.
    if only.is_none() {
        let known: Vec<String> =
            compiled.ontology.object_types.iter().flat_map(|(ty, t)| t.rules.keys().map(String::as_str).chain([QUARANTINED]).map(move |name| format!("{ty}.{name}"))).collect();
        closed += client.execute(
            "UPDATE sepia.flags SET closed_at = now() WHERE kind = 'rule' AND closed_at IS NULL AND NOT (object_type || '.' || rule = ANY($1))",
            &[&known],
        )? as i64;
    }
    let work = work_from_flags(client, only)?;
    let mut out = json!({ "opened": opened, "closed": closed, "work": work });
    if !problems.is_empty() {
        out["not_checked"] = json!(problems);
    }
    Ok(out)
}

/// The most signals of one rule given their path in one refresh. The rest keep the rule's clearance until the next.
const MOST_EXPLAINED: i64 = 200;

/// Gives each open signal of a rule that has no path yet the path that explains it, and that path's clearance, or says
/// it has none, keeping the rule's (`crate::evidence`). The signal's work follows its clearance.
fn explain_open<C: GenericClient>(client: &mut C, compiled: &Compiled, checker: &Checker<'_>, ty: &str, rule: &str, only: Option<(&str, &[String])>) -> Result<(), String> {
    let Some(when) = compiled.ontology.object_types.get(ty).and_then(|t| t.rules.get(rule)).and_then(|r| r.when.as_deref()) else { return Ok(()) };
    let reads = crate::evidence::rule_reads(compiled, checker, ty, when);
    if !crate::evidence::worth_explaining(checker, ty, rule, &reads) {
        return Ok(());
    }
    let ids = only.map(|(_, ids)| ids);
    let due = client
        .query(
            "SELECT id, object_id FROM sepia.flags WHERE kind = 'rule' AND closed_at IS NULL AND object_type = $1 AND rule = $2 AND evidence IS NULL
               AND ($3::text[] IS NULL OR object_id = ANY($3)) ORDER BY id LIMIT $4",
            &[&ty, &rule, &ids, &MOST_EXPLAINED],
        )
        .map_err(|e| e.to_string())?;
    for row in due {
        let (flag, object): (i64, String) = (row.get(0), row.get(1));
        let (level, compartments, evidence) = match crate::evidence::explain(client, compiled, checker, ty, rule, when, &reads, &object)? {
            Some((need, evidence)) => (need.level as i32, need.compartments.into_iter().collect::<Vec<_>>(), evidence),
            None => {
                let need = checker.member_need(ty, rule);
                (need.level as i32, need.compartments.into_iter().collect(), json!({ "path": null }))
            }
        };
        client
            .execute("UPDATE sepia.flags SET level = $2, compartments = $3, evidence = $4 WHERE id = $1", &[&flag, &level, &compartments, &evidence])
            .map_err(|e| e.to_string())?;
        client
            .execute("UPDATE sepia.work_items SET level = $2, compartments = $3 WHERE kind = 'item' AND flag_id = $1 AND origin = 'rule'", &[&flag, &level, &compartments])
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// What a threshold's signal is on: its type, and a group of its records in place of one record's id. A record's id
/// never starts with `~`, so the two can't be confused. The whole set is `~`, and a group is `~` and its key as JSON,
/// such as `~"key_accounts"` or `~"Customer/K1001"`.
pub const GROUP: &str = "~";

/// The group id of a threshold's signal, from its key, or for the whole set when it has no `by`.
pub fn group_id(key: Option<&Value>) -> String {
    match key {
        None => GROUP.to_string(),
        Some(key) => format!("{GROUP}{key}"),
    }
}

/// A value as the number a line compares with: a number, or the amount of money.
pub fn as_number(value: &Value) -> Option<f64> {
    match value {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.parse().ok(),
        Value::Object(m) => m.get("amount").and_then(as_number),
        _ => None,
    }
}

/// Opens and closes a threshold's signals: one for each group whose value is past the line. It's worked out at the
/// rule's own requirement, counting only the records an actor with exactly that clearance could read, and a link into
/// a record above it leads nowhere, so a group is never a record above it. Closing is worked out the same way, so
/// whoever may see a signal could have worked out when it opened and closed.
fn threshold<C: GenericClient>(client: &mut C, compiled: &Compiled, checker: &Checker<'_>, ty: &str, name: &str, rule: &sepia_ontology::model::Rule, next: &Cell<usize>) -> Result<(i64, i64), String> {
    let t = compiled.ontology.object_types.get(ty).ok_or("its type is gone")?;
    let measure = rule.measure.as_deref().ok_or("it has no measure")?;
    let f = t.functions.get(measure).filter(|f| f.over == "set").ok_or_else(|| format!("`{measure}` isn't a metric"))?;
    let need = checker.member_need(ty, name);
    let level = need.level;
    let root = V::Rec { ty: ty.to_string(), id: "r._id".to_string(), alias: Some("r".to_string()) };
    let joins = Joins::default();
    let mut wheres = vec![format!("r._level <= {level}")];
    if let Some(filter) = rule.filter.as_deref() {
        let condition = Translator::new(&compiled.ontology, Mode::Guarded(level), Some(root.clone()), next).joining(&joins).translate(filter).and_then(|v| bool_sql(&v))?;
        wheres.push(format!("COALESCE({condition}, FALSE)"));
    }
    let (key_sql, by_record) = match rule.by.as_deref() {
        Some(by) => {
            let key = Translator::new(&compiled.ontology, Mode::Guarded(level), Some(root), next).joining(&joins).translate(by)?;
            (json_sql(&key)?, matches!(key, V::Rec { .. }))
        }
        None => ("NULL::jsonb".to_string(), false),
    };
    let target = table(ty);
    let records = ListV { from: format!("unnest(g.ids) AS u(_id) JOIN {target} rec ON rec._id = u._id"), wheres: Vec::new(), item: V::Rec { ty: ty.to_string(), id: "rec._id".to_string(), alias: Some("rec".to_string()) } };
    let value = Translator::new(&compiled.ontology, Mode::Guarded(level), None, next).over_records(records).translate(&f.expression)?;
    let sql = format!(
        "WITH m AS MATERIALIZED (SELECT r._id, {key_sql} AS k FROM {target} r{joined} WHERE {wheres}),
              g AS MATERIALIZED (SELECT k, array_agg(_id) AS ids, count(*) AS n FROM m GROUP BY k)
         SELECT g.k, {value} AS v, g.n FROM g",
        joined = joins.sql(),
        wheres = wheres.join(" AND "),
        value = json_sql(&value)?,
    );
    let rows = client.query_typed(&sql, &[]).map_err(|e| e.to_string())?;
    let line = rule.above.or(rule.below).ok_or("it has no line")?;
    let past = |v: f64| if rule.above.is_some() { v > line } else { v < line };
    let (mut ids, mut evidence) = (Vec::new(), Vec::new());
    for row in &rows {
        let key: Option<Value> = row.get(0);
        let value: Option<Value> = row.get(1);
        let Some(number) = value.as_ref().and_then(as_number) else { continue };
        if !past(number) {
            continue;
        }
        let key = if rule.by.is_some() { Some(key.unwrap_or(Value::Null)) } else { None };
        ids.push(group_id(key.as_ref()));
        evidence.push(json!({
            "threshold": { "measure": measure, "by": rule.by, "where": rule.filter, "above": rule.above, "below": rule.below },
            "group": key,
            "group_is_a_record": by_record,
            "value": value,
            "records": row.get::<_, i64>(2),
            "unit": f.unit,
        }));
    }
    let compartments: Vec<&str> = need.compartments.iter().map(String::as_str).collect();
    let severity = rule.severity.clone().unwrap_or_else(|| "low".to_string());
    let row = client
        .query_one(
            "WITH now_open AS MATERIALIZED (SELECT * FROM unnest($6::text[], $7::jsonb[]) AS n(id, evidence)),
             closing AS (
                 UPDATE sepia.flags f SET closed_at = now()
                 WHERE f.kind = 'rule' AND f.closed_at IS NULL AND f.object_type = $1 AND f.rule = $2
                   AND NOT EXISTS (SELECT 1 FROM now_open n WHERE n.id = f.object_id)
                 RETURNING 1
             ),
             still AS (
                 UPDATE sepia.flags f SET evidence = n.evidence FROM now_open n
                 WHERE f.kind = 'rule' AND f.closed_at IS NULL AND f.object_type = $1 AND f.rule = $2 AND f.object_id = n.id
                 RETURNING 1
             ),
             opening AS (
                 INSERT INTO sepia.flags (object_type, object_id, kind, rule, severity, level, compartments, evidence)
                 SELECT $1, n.id, 'rule', $2, $3, $4, $5, n.evidence FROM now_open n
                 ON CONFLICT (object_type, object_id, rule) WHERE kind = 'rule' AND closed_at IS NULL DO NOTHING
                 RETURNING 1
             )
             SELECT (SELECT count(*) FROM opening), (SELECT count(*) FROM closing), (SELECT count(*) FROM still)",
            &[&ty, &name, &severity, &(level as i32), &compartments, &ids, &evidence],
        )
        .map_err(|e| e.to_string())?;
    Ok((row.get(0), row.get(1)))
}

/// Every open rule flag has a piece of work, and the work is resolved when its flag closes by itself. Who owns new
/// work comes from the routing in settings; failing that, whoever watched, for a rule drafted from a watch; failing
/// that, an agent that handles the rule; and otherwise nobody yet, so it shows as unowned. A record's quarantine is a
/// data problem for whoever manages the pipeline, not work.
fn work_from_flags<C: GenericClient>(client: &mut C, only: Option<(&str, &[String])>) -> Result<Value, Problem> {
    let (ty, ids) = match only {
        Some((ty, ids)) => (Some(ty), Some(ids)),
        None => (None, None),
    };
    let made = client.query_typed_one(
        "WITH waiting AS (
             SELECT f.id, f.object_type, f.object_id, f.rule, f.level, f.compartments, f.object_type || '.' || f.rule AS key
             FROM sepia.flags f
             WHERE f.kind = 'rule' AND f.closed_at IS NULL AND f.rule <> $3
               AND ($1::text IS NULL OR f.object_type = $1) AND ($2::text[] IS NULL OR f.object_id = ANY($2))
               AND NOT EXISTS (SELECT 1 FROM sepia.work_items w WHERE w.kind = 'item' AND w.flag_id = f.id)
         ),
         made AS (
             INSERT INTO sepia.work_items (object, flag_id, title, origin, made_by, owner_kind, owner, due_at, level, compartments)
             SELECT n.object_type || '/' || n.object_id, n.id, n.rule, 'rule', 'rule',
                    COALESCE(rt.owner_kind, CASE WHEN wa.person IS NOT NULL THEN 'person' WHEN ag.id IS NOT NULL THEN 'agent' END), COALESCE(rt.owner, wa.person, ag.id),
                    CASE WHEN rt.due_days IS NOT NULL THEN now() + make_interval(days => rt.due_days) END, n.level, n.compartments
             FROM waiting n
             LEFT JOIN sepia.work_routing rt ON rt.rule = n.key
             LEFT JOIN LATERAL (
                 SELECT x.id AS person FROM sepia.watches wt JOIN sepia.actors x ON x.id = wt.watched_by
                 WHERE wt.rule = n.key AND x.disabled_at IS NULL ORDER BY wt.id DESC LIMIT 1
             ) wa ON true
             LEFT JOIN LATERAL (
                 SELECT a.id FROM sepia.agents a JOIN sepia.actors x ON x.id = a.id
                 WHERE a.enabled AND x.disabled_at IS NULL AND (n.key = ANY(a.handles) OR COALESCE(a.trigger -> 'flags', '[]'::jsonb) ? n.key)
                 ORDER BY a.id LIMIT 1
             ) ag ON true
             ON CONFLICT (flag_id) WHERE kind = 'item' AND flag_id IS NOT NULL DO NOTHING
             RETURNING id
         ),
         noted AS (INSERT INTO sepia.work_events (item_id, actor, kind) SELECT id, 'rule', 'opened' FROM made RETURNING 1),
         resolved AS (
             UPDATE sepia.work_items w SET state = 'resolved', closed_at = now(), outcome = 'Resolved by the data.', outcome_level = 0, outcome_compartments = '{}'
             FROM sepia.flags f
             WHERE f.id = w.flag_id AND w.kind = 'item' AND f.closed_at IS NOT NULL AND w.state IN ('open', 'in_progress', 'waiting')
               AND ($1::text IS NULL OR f.object_type = $1) AND ($2::text[] IS NULL OR f.object_id = ANY($2))
             RETURNING w.id
         ),
         said AS (INSERT INTO sepia.work_events (item_id, actor, kind, text) SELECT id, 'rule', 'state', 'resolved' FROM resolved RETURNING 1)
         SELECT (SELECT count(*) FROM made), (SELECT count(*) FROM resolved), (SELECT count(*) FROM noted) + (SELECT count(*) FROM said)",
        &[(&ty, Type::TEXT), (&ids, Type::TEXT_ARRAY), (&QUARANTINED, Type::TEXT)],
    )?;
    Ok(json!({ "opened": made.get::<_, i64>(0), "resolved": made.get::<_, i64>(1) }))
}

/// A rejected call raises the built-in flag, which stays open until a person closes it. Only someone who
/// could run the action sees it, because it can hold what the other system said about it.
pub fn raise_rejected<C: GenericClient>(client: &mut C, checker: &Checker<'_>, run: &Run, message: &str) -> Result<(), Problem> {
    let Some(id) = &run.object_id else { return Ok(()) };
    let need = checker.run_need(&run.ty, &run.action);
    let compartments: Vec<&str> = need.compartments.iter().map(String::as_str).collect();
    client.execute(
        "INSERT INTO sepia.flags (object_type, object_id, kind, rule, severity, message, level, compartments, run_id)
         VALUES ($1, $2, 'rejected', 'action_rejected', 'high', $3, $4, $5, $6)",
        &[&run.ty, id, &message, &(need.level as i32), &compartments, &run.id],
    )?;
    Ok(())
}
