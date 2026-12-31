//! Flags and notes, and asking a source again.

use super::*;
use crate::engine::{Call, Engine, Refusal, untrusted};
use crate::tools::{optional_string, string_arg};
use sepia_actions::flags;
use sepia_ontology::check::Need;
use sepia_schema::{table, text};
use serde_json::{Value, json};

/// A stored flag as an actor sees it. What's written by hand or came back from another system is marked,
/// because it isn't an instruction.
fn raised_flag(row: &postgres::Row) -> Value {
    let mut flag = json!({
        "id": row.get::<_, i64>(0),
        "kind": row.get::<_, String>(1),
        "severity": row.get::<_, String>(3),
        "opened_at": row.get::<_, String>(8),
    });
    if let Some(rule) = row.get::<_, Option<String>>(2) {
        flag["rule"] = json!(rule);
    }
    if let Some(message) = row.get::<_, Option<String>>(4) {
        flag["message"] = untrusted(json!(message));
    }
    if let Some(evidence) = row.get::<_, Option<Value>>(5) {
        if row.get::<_, String>(1) == "rule" {
            // A rule's flag keeps the path that explains it, written by Sepia, and nothing else.
            if evidence["path"].is_array() {
                flag["path"] = evidence["path"].clone();
            }
        } else {
            flag["evidence"] = untrusted(evidence);
        }
    }
    if let Some(person) = row.get::<_, Option<String>>(6) {
        flag["raised_by"] = json!(person);
    }
    if let Some(run) = row.get::<_, Option<i64>>(7) {
        flag["run"] = json!(run);
    }
    flag
}

/// Every address a model put in an action's values, such as `to`, `cc` or `bcc`, each in lower case. A value may hold
/// several, separated by commas or semicolons, with spaces around each, which a connector takes off as it sends. This
/// counts more than `mail::is_address` does, such as one with a dot at its end, since a connector may still send to it.
/// An address inside a sentence isn't one a connector sends to.
pub(super) fn given_addresses(params: &Value) -> Vec<String> {
    let mut out = Vec::new();
    let around = |c: char| c.is_whitespace() || c.is_control();
    let mut take = |text: &str| {
        for part in text.split([',', ';']) {
            let part = part.trim_matches(around).trim_start_matches('<').trim_end_matches('>').trim_matches(around).to_lowercase();
            let address = part.split_once('@').is_some_and(|(local, domain)| !local.is_empty() && domain.contains('.')) && !part.contains(around);
            if address && !out.contains(&part) {
                out.push(part);
            }
        }
    };
    for value in params.as_object().into_iter().flat_map(|m| m.values()) {
        match value {
            Value::String(text) => take(text),
            Value::Array(items) => items.iter().filter_map(Value::as_str).for_each(&mut take),
            _ => {}
        }
    }
    out
}

impl Engine<'_> {
    pub(crate) fn raise_flag(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        let (ty, id) = self.visible(call, string_arg(args, "object")?)?;
        let severity = string_arg(args, "severity")?;
        if !["low", "medium", "high"].contains(&severity) {
            return Err(Refusal::new("bad_severity", format!("`{severity}` isn't a severity."), "Use low, medium or high."));
        }
        let message = string_arg(args, "message")?;
        let flag = self.hand_flag(call, ty, &id, severity, message, args.get("evidence").cloned())?;
        Ok(json!({ "flag": flag, "object": format!("{ty}/{id}"), "severity": severity }))
    }

    /// Raises a flag by hand on a record the actor may read. Its message can hold anything they could read, so it's
    /// kept at their clearance, and only someone cleared as they are reads it.
    pub(crate) fn hand_flag(&mut self, call: &mut Call<'_>, ty: &str, id: &str, severity: &str, message: &str, evidence: Option<Value>) -> Result<i64, Refusal> {
        let held: Vec<String> = call.actor.clearance.compartments.iter().cloned().collect();
        let level = call.actor.clearance.level as i32;
        let rows = self.rows(
            "INSERT INTO sepia.flags (object_type, object_id, kind, severity, message, evidence, level, compartments, raised_by)
             VALUES ($1, $2, 'hand', $3, $4, $5, $6, $7, $8) RETURNING id",
            &[&ty, &id, &severity, &message, &evidence, &level, &held, &call.actor.id],
        )?;
        call.records.push(format!("{ty}/{id}"));
        Ok(rows[0].get(0))
    }

    /// The session an internal agent is working in, if this is one. Its notes and follow-ups are its own, so nobody
    /// else writes them, and they're tied to the session that wrote them.
    fn internal_agent(&mut self, call: &Call<'_>) -> Result<Option<i64>, Refusal> {
        let only = || Refusal::new("agent_only", "Only an internal agent keeps notes and follow-ups.", "Say what's left in your answer instead.");
        if call.actor.kind != "agent" {
            return Err(only());
        }
        if self.rows("SELECT 1 FROM sepia.agents WHERE id = $1", &[&call.actor.id])?.is_empty() {
            return Err(only());
        }
        Ok(call.actor.via.as_deref().and_then(|v| v.strip_prefix("session:")).and_then(|n| n.parse().ok()))
    }

    pub(crate) fn note(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        let session = self.internal_agent(call)?;
        let (ty, id) = self.visible(call, string_arg(args, "object")?)?;
        let text = string_arg(args, "text")?.trim();
        if text.is_empty() || text.chars().count() > 2000 {
            return Err(Refusal::new("bad_note", "A note is some text, at most 2000 characters.", "Write it shorter."));
        }
        let object = format!("{ty}/{id}");
        // It can hold anything the agent read, so it needs the same clearance to read again.
        let level = call.actor.clearance.level as i32;
        let held: Vec<String> = call.actor.clearance.compartments.iter().cloned().collect();
        let rows = self.rows(
            "INSERT INTO sepia.agent_notes (agent, object, text, session_id, level, compartments) VALUES ($1, $2, $3, $4, $5, $6) RETURNING id",
            &[&call.actor.id, &object, &text, &session, &level, &held],
        )?;
        call.records.push(object.clone());
        Ok(json!({ "noted": rows[0].get::<_, i64>(0), "object": object }))
    }

    pub(crate) fn check_again(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        let session = self.internal_agent(call)?;
        let (ty, id) = self.visible(call, string_arg(args, "object")?)?;
        let days = args.get("in_days").and_then(Value::as_f64).filter(|d| (0.01..=90.0).contains(d));
        let Some(days) = days else { return Err(Refusal::new("bad_days", "`in_days` is a number of days, from 0.01 to 90.", "Say how many days from now.")) };
        let why = string_arg(args, "why")?.trim();
        if why.is_empty() || why.chars().count() > 500 {
            return Err(Refusal::new("bad_why", "Say what to check then, in at most 500 characters.", "Write it shorter."));
        }
        let object = format!("{ty}/{id}");
        let level = call.actor.clearance.level as i32;
        let held: Vec<String> = call.actor.clearance.compartments.iter().cloned().collect();
        // One follow-up per record: asking again moves it.
        let moved = self.rows(
            "UPDATE sepia.work_items SET due_at = now() + make_interval(secs => $3), why = $4, asked_in = $5, level = $6, compartments = $7
             WHERE kind = 'agent_run' AND owner = $1 AND object = $2 AND reason = 'check_again' AND state = 'due' RETURNING id, due_at::text",
            &[&call.actor.id, &object, &(days * 86400.0), &why, &session, &level, &held],
        )?;
        let row = match moved.first() {
            Some(row) => row.clone(),
            None => self.rows(
                "INSERT INTO sepia.work_items (kind, owner_kind, owner, object, reason, why, state, due_at, asked_in, level, compartments) VALUES ('agent_run', 'agent', $1, $2, 'check_again', $4, 'due', now() + make_interval(secs => $3), $5, $6, $7) RETURNING id, due_at::text",
                &[&call.actor.id, &object, &(days * 86400.0), &why, &session, &level, &held],
            )?[0]
                .clone(),
        };
        call.records.push(object.clone());
        Ok(json!({ "work": row.get::<_, i64>(0), "object": object, "due_at": row.get::<_, String>(1) }))
    }

    /// The flags on a record that aren't worked out from a rule, for `open`.
    pub(crate) fn raised_flags_on(&mut self, call: &Call<'_>, ty: &str, id: &str) -> Result<Vec<Value>, Refusal> {
        let ids = self.ids_of(ty, id)?;
        let level = call.actor.clearance.level as i32;
        let held: Vec<String> = call.actor.clearance.compartments.iter().cloned().collect();
        let rows = self.rows(
            "SELECT id, kind, rule, severity, message, evidence, raised_by, run_id, opened_at::text FROM sepia.flags
             WHERE object_type = $1 AND object_id = ANY($2) AND closed_at IS NULL AND kind <> 'rule' AND level <= $3 AND compartments <@ $4 ORDER BY id",
            &[&ty, &ids, &level, &held],
        )?;
        Ok(rows.iter().map(raised_flag).collect())
    }

    pub(crate) fn close_flag(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        people_only(call)?;
        let id = int_arg(args, "id")?;
        let note = optional_string(args, "note");
        let missing = || Refusal::new("not_found", "There's no such flag, or you can't read it.", "Use `flags` to find flags.");
        let rows = self.rows("SELECT object_type, object_id, kind, level, compartments, closed_at IS NOT NULL FROM sepia.flags WHERE id = $1 FOR UPDATE", &[&id])?;
        let row = rows.first().ok_or_else(missing)?;
        let (ty, object, kind, level, compartments, closed): (String, String, String, i32, Vec<String>, bool) = (row.get(0), row.get(1), row.get(2), row.get(3), row.get(4), row.get(5));
        let need = Need { level: level as usize, compartments: compartments.into_iter().collect() };
        if !call.actor.clearance.covers(&need) || self.visible(call, &format!("{ty}/{object}")).is_err() {
            return Err(missing());
        }
        if kind == "rule" {
            return Err(Refusal::new("closes_by_itself", "A flag from a rule closes by itself, when its condition stops being true.", "Deal with what it's about."));
        }
        if closed {
            return Err(Refusal::new("already_closed", "This flag is already closed.", "Use `flags` to see what's open."));
        }
        self.rows("UPDATE sepia.flags SET closed_at = now(), closed_by = $2, closing_note = $3 WHERE id = $1 RETURNING 1", &[&id, &call.actor.id, &note])?;
        call.records.push(format!("{ty}/{object}"));
        Ok(json!({ "flag": id, "closed": true }))
    }

    pub(crate) fn list_flags(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        let only = optional_string(args, "type");
        if let Some(ty) = only {
            self.readable_type(call, ty)?;
        }
        let severity = optional_string(args, "severity");
        let only_rule = optional_string(args, "rule");
        // A condition on the flagged records, as `query` takes one, narrows them, read at the reader's clearance.
        let narrowing = optional_string(args, "filter").filter(|f| !f.trim().is_empty());
        if narrowing.is_some() && only.is_none() {
            return Err(Refusal::new("bad_filter", "A filter on flags is a condition on one type's records.", "Give `type` with it."));
        }
        let limit = args.get("limit").and_then(Value::as_i64).unwrap_or(50).clamp(1, MOST_LISTED);
        let offset = crate::tools::offset(args)?;
        let mut total = 0i64;
        let level = call.actor.clearance.level as i32;
        let held: Vec<String> = call.actor.clearance.compartments.iter().cloned().collect();
        let mut found = Vec::new();
        let counting = args.get("counts").and_then(Value::as_bool).unwrap_or(false);
        let mut counts = Vec::new();
        let compiled = self.compiled;
        let with = self.types_of("SELECT DISTINCT object_type FROM sepia.flags WHERE closed_at IS NULL", &[])?;
        for (ty, t) in &compiled.ontology.object_types {
            // The type that's asked for is read even without any, so a wrong condition on its records is still refused.
            if only.map_or(!with.contains(ty), |o| o != ty) || !self.can_read_type(call.actor, ty) {
                continue;
            }
            // A flag from a rule is seen only by actors who can read everything the rule reads, including a
            // record it follows a link into.
            let (readable, hidden) = self.rule_reach(call, ty)?;
            let narrowed = match narrowing {
                Some(filter) => format!(" AND {}", self.filter_sql(call, ty, filter)?),
                None => String::new(),
            };
            let matching = format!(
                "FROM sepia.flags f
                 LEFT JOIN sepia.merges m ON m.object_type = f.object_type AND m.from_id = f.object_id
                 JOIN {target} r ON r._id = COALESCE(m.into_id, f.object_id)
                 WHERE f.closed_at IS NULL AND f.object_type = $1 AND r._level <= $2 AND f.level <= $2 AND f.compartments <@ $3
                   AND (f.kind <> 'rule' OR f.rule = ANY($4)) AND ($5::text IS NULL OR f.severity = $5) AND ($6::text IS NULL OR f.rule = $6){hidden}{narrowed}",
                target = table(ty),
            );
            total += self.rows(&format!("SELECT count(*) {matching}"), &[ty, &level, &held, &readable, &severity, &only_rule])?[0].get::<_, i64>(0);
            // Counted with the same conditions as the flags themselves, so a count never says more than a list would.
            if counting {
                let rows = self.rows(&format!("SELECT f.kind, f.rule, f.severity, count(*) {matching} GROUP BY 1, 2, 3"), &[ty, &level, &held, &readable, &severity, &only_rule])?;
                for row in rows {
                    let rule: Option<String> = row.get(1);
                    let meaning = match rule.as_deref() {
                        Some(flags::QUARANTINED) => Some(flags::QUARANTINED_MEANING.to_string()),
                        Some(name) => t.rules.get(name).map(|r| r.meaning.clone()),
                        None => None,
                    };
                    let mut count = json!({ "type": ty, "kind": row.get::<_, String>(0), "rule": rule, "severity": row.get::<_, String>(2), "meaning": meaning, "open": row.get::<_, i64>(3) });
                    // What's at stake on them, where the rule says, summed over the values the reader may read.
                    if let Some(name) = rule.as_deref().filter(|r| t.rules.get(*r).is_some_and(|r| r.value.is_some())) {
                        let ids: Vec<String> = self
                            .rows(&format!("SELECT r._id {matching} AND f.kind = 'rule' AND f.rule = {}", text(name)), &[ty, &level, &held, &readable, &severity, &only_rule])?
                            .iter()
                            .map(|r| r.get(0))
                            .collect();
                        let values = self.rule_values(call, ty, name, &ids)?;
                        if !values.is_empty() {
                            count["value"] = crate::tools::summed(values.values());
                            count["valued"] = json!(values.len());
                        }
                    }
                    counts.push(count);
                }
                continue;
            }
            let rows = self.rows(
                &format!(
                    "SELECT f.id, f.kind, f.rule, f.severity, f.message, f.evidence, f.raised_by, f.run_id, f.opened_at::text, r._id {matching}
                     ORDER BY CASE f.severity WHEN 'high' THEN 0 WHEN 'medium' THEN 1 ELSE 2 END, f.id LIMIT {}",
                    limit + offset,
                ),
                &[ty, &level, &held, &readable, &severity, &only_rule],
            )?;
            let first = found.len();
            let objects: Vec<String> = rows.iter().map(|row| format!("{ty}/{}", row.get::<_, String>(9))).collect();
            let titles = self.titles_by_object(call, &objects)?;
            for (row, object) in rows.iter().zip(objects) {
                let mut flag = raised_flag(row);
                if let Some(rule) = row.get::<_, Option<String>>(2).and_then(|r| t.rules.get(&r)) {
                    flag["meaning"] = json!(rule.meaning);
                    flag["suggests"] = json!(rule.suggests);
                } else if row.get::<_, Option<String>>(2).as_deref() == Some(flags::QUARANTINED) {
                    flag["meaning"] = json!(flags::QUARANTINED_MEANING);
                }
                flag["object"] = json!(object);
                flag["title"] = json!(titles.get(&object));
                let rank = match row.get::<_, String>(3).as_str() {
                    "high" => 0,
                    "medium" => 1,
                    _ => 2,
                };
                call.records.push(object);
                found.push((rank, row.get::<_, i64>(0), flag));
            }
            // What's at stake on each, where its rule says, as the reader may read it.
            let mut by_rule: std::collections::BTreeMap<String, Vec<(usize, String)>> = std::collections::BTreeMap::new();
            for (at, row) in rows.iter().enumerate() {
                if let Some(rule) = row.get::<_, Option<String>>(2).filter(|r| row.get::<_, String>(1) == "rule" && t.rules.get(r).is_some_and(|r| r.value.is_some())) {
                    by_rule.entry(rule).or_default().push((first + at, row.get::<_, String>(9)));
                }
            }
            for (rule, flagged) in by_rule {
                let ids: Vec<String> = flagged.iter().map(|(_, id)| id.clone()).collect();
                let values = self.rule_values(call, ty, &rule, &ids)?;
                for (at, id) in flagged {
                    if let Some(value) = values.get(&id) {
                        found[at].2["value"] = value.clone();
                    }
                }
            }
        }
        if counting {
            let rank = |c: &Value| match c["severity"].as_str() {
                Some("high") => 0,
                Some("medium") => 1,
                _ => 2,
            };
            counts.sort_by_key(|c| (rank(c), -c["open"].as_i64().unwrap_or(0)));
            return Ok(json!({ "total": total, "counts": counts }));
        }
        found.sort_by_key(|(rank, id, _)| (*rank, *id));
        let flags: Vec<Value> = found.into_iter().skip(offset as usize).take(limit as usize).map(|(_, _, flag)| flag).collect();
        let mut out = json!({ "total": total, "flags": flags });
        if offset + (out["flags"].as_array().map_or(0, Vec::len) as i64) < total {
            out["more"] = json!(true);
        }
        Ok(out)
    }
}
