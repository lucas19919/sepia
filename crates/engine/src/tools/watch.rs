//! Watch, the fourth move: "tell me when this changes or crosses a
//! line", on a record, a set or a number. A watch drafts a rule, written by Sepia from the watch itself, never by a
//! model, so it works where no model is set. The rule goes to whoever looks after the model as a change, which they
//! review and publish like any other, and it does nothing until it's published. Once it's live, its signals go to
//! whoever watched, unless routing in Settings says otherwise.
//!
//! - A record: a flag on its type whose condition names that record, raised when a value of it changes from what it
//!   is now, or goes above or below a line.
//! - A set: a flag on each record that's in it, now or later, by the list's conditions or the records picked.
//! - A number: a threshold on one of the model's measures, over the records the analysis's conditions pick, by its
//!   breakdown or for one group of it, raised while the number is past the line.
//!
//! The rules it keeps:
//! - A watch is read at the clearance of whoever made it: everything it names has to be something they may read, a
//!   record they may read and a condition on what they may read, so nobody can name or count what's above them.
//! - The rule is kept at the clearance of whoever watched, through its entry under `security.rules`, since what it
//!   names came from what they read. So the rule, its signals and the change it's drafted in show only to readers
//!   cleared as they are, and a threshold is worked out at that clearance, counting what they could count.
//! - A condition can't name a record by hand, with `record(...)`, since nothing here could check it's one the person
//!   may read. Sepia names the records itself, from the ones it checked.

use super::*;
use sepia_ontology::check::Need;
use sepia_ontology::{Inputs, compile_full};
use sepia_ontology::check::Checker;

/// The longest name a drafted rule takes, before a number that keeps it apart from another.
const LONGEST_NAME: usize = 48;
/// How many records a watch on picked records may name.
const MOST_PICKED: usize = 50;

pub(super) fn definition() -> Value {
    json!({
        "name": "watch",
        "description": "Watches a record, a set or a number, so a signal is raised when it changes or crosses a line. It drafts a rule, which goes to whoever looks after the model as a change to review, and does nothing until it's published. Its signals then come to you. `about` is `record` (give `object`, the `value` to watch, and `changes`, `above` or `below`), `set` (give `type` and a `filter` or `ids`: a signal on each record in it, now or later), or `number` (give `measure` as Type.function, and `above` or `below`, with any `filter`, a breakdown `by`, one `group` of it, or `within_days` to count only recent records by `dated_by`), or `pattern` (from your own case, give `investigation`, `from`, a record on it, with `values`, each `{ value, above | below | is }`, and optionally `to`, a record on it linked to `from`, with `then`, conditions on it, and `within_days`, how soon after `from` it starts).",
        "inputSchema": {
            "type": "object",
            "properties": {
                "about": { "type": "string", "enum": ["record", "set", "number", "pattern"] },
                "object": { "type": "string" },
                "value": { "type": "string" },
                "changes": { "type": "boolean" },
                "above": { "type": "number" },
                "below": { "type": "number" },
                "type": { "type": "string" },
                "filter": { "type": "string" },
                "ids": { "type": "array", "items": { "type": "string" } },
                "measure": { "type": "string" },
                "by": { "type": "string" },
                "group": {},
                "within_days": { "type": "integer" },
                "dated_by": { "type": "string" },
                "severity": { "type": "string", "enum": ["low", "medium", "high"] },
                "investigation": { "type": "integer" },
                "from": { "type": "string" },
                "to": { "type": "string" },
                "values": { "type": "array", "items": { "type": "object" } },
                "then": { "type": "array", "items": { "type": "object" } },
                "within_days": { "type": "integer" }
            },
            "required": ["about"]
        }
    })
}

/// A name in words: `days_to_get_paid` is "days to get paid".
pub(crate) fn spaced(name: &str) -> String {
    name.replace('_', " ")
}

/// A string written into CEL, quoted so nothing in it can end the literal.
pub(crate) fn quoted(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

/// A number as a person reads it, and as CEL writes it.
pub(crate) fn number_text(n: f64) -> String {
    if n.fract() == 0.0 && n.abs() < 1e15 { format!("{}", n as i64) } else { format!("{n}") }
}

/// A number as part of a rule's name: 55 is `55`, and 0.5 is `0_5`.
fn number_name(n: f64) -> String {
    number_text(n).replace(['.', '-'], "_")
}

/// The line a watch crosses: above or below a number, as the rule writes it and as a person reads it.
struct Line {
    above: Option<f64>,
    below: Option<f64>,
}

impl Line {
    fn from(args: &Value) -> Result<Option<Line>, Refusal> {
        let above = args.get("above").and_then(Value::as_f64);
        let below = args.get("below").and_then(Value::as_f64);
        match (above, below) {
            (Some(_), Some(_)) => Err(Refusal::new("two_lines", "A watch has one line, so give `above` or `below`, not both.", "Keep one, and watch again for the other.")),
            (None, None) => Ok(None),
            _ => Ok(Some(Line { above, below })),
        }
    }

    fn number(&self) -> f64 {
        self.above.or(self.below).unwrap_or_default()
    }

    fn op(&self) -> &'static str {
        if self.above.is_some() { ">" } else { "<" }
    }

    fn words(&self) -> String {
        format!("{} {}", if self.above.is_some() { "goes above" } else { "goes below" }, number_text(self.number()))
    }

    fn name(&self) -> String {
        format!("{}_{}", if self.above.is_some() { "above" } else { "below" }, number_name(self.number()))
    }
}

/// What a watch drafted: the rule, where it goes, what it needs, and what it says in words.
pub(crate) struct Drafted {
    pub ty: String,
    pub name: String,
    pub definition: Value,
    /// The rule's entry under `security.rules`: the clearance of whoever watched.
    pub security: Option<Value>,
    pub need: Need,
    /// What the watch says, in Sepia's words, as the change is called.
    pub said: String,
    pub about: Value,
}

impl<'a> Engine<'a> {
    /// A record the person may read, by its address, with its level.
    fn watched_record(&mut self, call: &mut Call<'_>, object: &str) -> Result<(String, String, usize), Refusal> {
        let (ty, id) = self.visible(call, object)?;
        let ty = ty.to_string();
        let level: i32 = self.rows(&format!("SELECT _level FROM {} WHERE _id = $1", table(&ty)), &[&id])?.first().map(|r| r.get(0)).unwrap_or(0);
        call.records.push(format!("{ty}/{id}"));
        Ok((ty, id, level.max(0) as usize))
    }

    /// A condition the person gave, checked as a filter they may use.
    fn watched_filter(&self, call: &Call<'_>, ty: &str, filter: &str) -> Result<(), Refusal> {
        if filter.contains("record(") {
            return Err(Refusal::new("names_a_record", "A watch's condition can't name a record by hand.", "Pick the records, or watch one record from its page."));
        }
        self.filter_sql(call, ty, filter).map(|_| ())
    }

    /// A value as a CEL literal of its kind, for a condition that compares with it.
    pub(crate) fn literal(&mut self, call: &mut Call<'_>, ty: Option<&Ty>, value: &Value) -> Result<(String, String, Option<usize>), Refusal> {
        let bad = || Refusal::new("bad_value", format!("`{value}` can't be watched for."), "Watch a text, a number, a yes or no, a date, or a record.");
        Ok(match value {
            Value::Null => ("null".to_string(), "empty".to_string(), None),
            Value::Bool(b) => (b.to_string(), if *b { "yes" } else { "no" }.to_string(), None),
            Value::Number(n) => {
                let n = n.as_f64().ok_or_else(bad)?;
                (number_text(n), number_text(n), None)
            }
            Value::String(s) if matches!(ty, Some(Ty::Rec(_))) => {
                let (of, id, level) = self.watched_record(call, s)?;
                let title = self.title_of(call, &of, &id)?;
                let words = title.as_str().map(str::to_string).unwrap_or_else(|| format!("{of} {id}"));
                (format!("record({})", quoted(&format!("{of}/{id}"))), words, Some(level))
            }
            Value::String(s) if matches!(ty, Some(Ty::Date)) => (format!("date({})", quoted(s)), s.clone(), None),
            Value::String(s) => (quoted(s), spaced(s), None),
            _ => return Err(bad()),
        })
    }

    /// A name for the rule, free on the type and among other watches' rules.
    pub(crate) fn free_rule_name(&mut self, ty: &str, base: &str) -> Result<String, Refusal> {
        let mut base: String = base.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_').collect::<String>().to_lowercase();
        base.truncate(LONGEST_NAME);
        let base = base.trim_matches('_').to_string();
        let base = if base.starts_with(|c: char| c.is_ascii_lowercase()) { base } else { format!("watch_{base}") };
        let t = self.object_type(ty).expect("checked");
        let taken: Vec<String> = self.rows("SELECT rule FROM sepia.watches WHERE rule LIKE $1", &[&format!("{ty}.%")])?.iter().map(|r| r.get::<_, String>(0)).collect();
        let free = |name: &str| {
            !t.properties.contains_key(name) && !t.links.contains_key(name) && !t.functions.contains_key(name) && !t.rules.contains_key(name) && !t.actions.contains_key(name) && !taken.contains(&format!("{ty}.{name}"))
        };
        if free(&base) {
            return Ok(base);
        }
        (2..1000).map(|n| format!("{base}_{n}")).find(|name| free(name)).ok_or_else(|| Refusal::new("too_many", "There are too many watches like this one already.", "Ask whoever looks after the model about the ones there are."))
    }

    /// The record watch: a flag whose condition names the record.
    fn draft_record(&mut self, call: &mut Call<'_>, args: &Value, severity: &str) -> Result<Drafted, Refusal> {
        let (ty, id, _) = self.watched_record(call, string_arg(args, "object")?)?;
        let value = string_arg(args, "value")?.trim().to_string();
        let t = self.object_type(&ty).expect("visible");
        let readable_value = t.properties.contains_key(&value) || t.functions.get(&value).is_some_and(|f| f.over != "set");
        if !readable_value || !call.actor.clearance.covers(&self.checker.member_need(&ty, &value)) {
            return Err(Refusal::new("unknown_value", format!("{ty} has no value `{value}` that you can read."), "Pick one of the values its page shows you."));
        }
        let checked = self.usable(call, &ty, &value, "watch")?;
        let title = self.title_of(call, &ty, &id)?;
        let who = title.as_str().map(str::to_string).unwrap_or_else(|| format!("{ty} {id}"));
        let this = format!("this == record({})", quoted(&format!("{ty}/{id}")));
        let line = Line::from(args)?;
        let (when, said, name) = match (args.get("changes").and_then(Value::as_bool).unwrap_or(false), &line) {
            (true, None) => {
                if matches!(checked.ty, Ty::Money | Ty::List(_) | Ty::Text) {
                    return Err(Refusal::new("cant_watch_changes", format!("`{value}` can't be watched for changes."), "Watch it for going above or below a line instead."));
                }
                // What it is now, read as the person may read it, is the value it changes from.
                let current = self.current_value(call, &ty, &id, &value)?;
                if current.get("withheld").is_some() {
                    return Err(Refusal::new("unknown_value", format!("You can't read `{value}` on this record."), "Pick one of the values its page shows you."));
                }
                let current = current.get("untrusted_text").cloned().unwrap_or(current);
                let (literal, words, _) = self.literal(call, Some(&checked.ty), &current)?;
                let changed = if literal == "null" { format!("{value} != null") } else { format!("({value} == null || {value} != {literal})") };
                (format!("{this} && {changed}"), format!("Tell me when {}'s {} changes from {words}.", who, spaced(&value)), format!("{}_changes", value))
            }
            (false, Some(line)) => {
                let compared = match checked.ty {
                    Ty::Int | Ty::Dec | Ty::Any => format!("{value} {} {}", line.op(), number_text(line.number())),
                    Ty::Money => {
                        let currency = self.current_value(call, &ty, &id, &value)?["currency"].as_str().map(str::to_string);
                        let Some(currency) = currency else {
                            return Err(Refusal::new("no_currency", format!("`{value}` has no amount to compare with now."), "Watch it once it has one."));
                        };
                        format!("{value} {} money({}, {})", line.op(), number_text(line.number()), quoted(&currency))
                    }
                    _ => return Err(Refusal::new("not_a_number", format!("`{value}` isn't a number, so it has no line to cross."), "Watch it for changes instead.")),
                };
                (format!("{this} && {compared}"), format!("Tell me when {}'s {} {}.", who, spaced(&value), line.words()), format!("{}_{}", value, line.name()))
            }
            (true, Some(_)) => return Err(Refusal::new("two_conditions", "Watch for a change or a line, not both.", "Give `changes`, or `above` or `below`.")),
            (false, None) => return Err(Refusal::new("missing_condition", "Say what to watch for.", "Give `changes: true`, or `above` or `below` with a number.")),
        };
        let name = self.free_rule_name(&ty, &format!("watch_{name}"))?;
        let definition = json!({ "kind": "flag", "when": when, "severity": severity, "meaning": format!("A watch on one record: {}", lower_first(&said)) });
        Ok(Drafted { about: json!({ "about": "record", "object": format!("{ty}/{id}"), "value": value }), ty, name, definition, security: None, need: Need::default(), said })
    }

    /// The set watch: a flag on each record in it, by its conditions or the records picked.
    fn draft_set(&mut self, call: &mut Call<'_>, args: &Value, severity: &str) -> Result<Drafted, Refusal> {
        let ty = string_arg(args, "type")?.to_string();
        self.readable_type(call, &ty)?;
        let filter = optional_string(args, "filter").map(str::trim).filter(|f| !f.is_empty()).map(str::to_string);
        let ids: Vec<String> = args.get("ids").and_then(Value::as_array).into_iter().flatten().filter_map(|v| v.as_str().map(str::to_string)).collect();
        if ids.len() > MOST_PICKED {
            return Err(Refusal::new("too_many_picked", format!("A watch can name at most {MOST_PICKED} records."), "Watch the list by its conditions instead."));
        }
        let mut parts = Vec::new();
        if let Some(filter) = &filter {
            self.watched_filter(call, &ty, filter)?;
            parts.push(format!("({filter})"));
        }
        if !ids.is_empty() {
            let mut named = Vec::new();
            for id in &ids {
                let (_, id, _) = self.watched_record(call, &format!("{ty}/{id}"))?;
                named.push(format!("this == record({})", quoted(&format!("{ty}/{id}"))));
            }
            parts.push(format!("({})", named.join(" || ")));
        }
        if parts.is_empty() {
            return Err(Refusal::new("whole_type", "A watch on a set needs its conditions or the records picked.", "Narrow the list first, or pick the records to watch."));
        }
        let plural = spaced(&ty).to_lowercase();
        let said = match (&filter, ids.len()) {
            (Some(filter), 0) => format!("Tell me about each {plural} where {filter}, now and as more join."),
            (None, n) => format!("Tell me about each of these {n} {plural} records."),
            (Some(filter), n) => format!("Tell me about each of these {n} {plural} records where {filter}."),
        };
        let base = if ids.is_empty() { "watch_list".to_string() } else { "watch_picked".to_string() };
        let name = self.free_rule_name(&ty, &base)?;
        let definition = json!({ "kind": "flag", "when": parts.join(" && "), "severity": severity, "meaning": format!("A watch on a set: {}", lower_first(&said)) });
        Ok(Drafted { about: json!({ "about": "set", "type": ty, "filter": filter, "ids": ids }), ty, name, definition, security: None, need: Need::default(), said })
    }

    /// The number watch: a threshold on a measure.
    fn draft_number(&mut self, call: &mut Call<'_>, args: &Value, severity: &str) -> Result<Drafted, Refusal> {
        let measure = string_arg(args, "measure")?;
        let unknown = || Refusal::new("unknown_metric", format!("There's no measure `{measure}` that you can read."), "Name it as Type.function. `measures` lists them.");
        let (ty, function) = measure.split_once('.').ok_or_else(unknown)?;
        let (ty, function) = (ty.to_string(), function.to_string());
        if !self.can_read_type(call.actor, &ty) {
            return Err(unknown());
        }
        let t = self.object_type(&ty).expect("checked");
        let f = t.functions.get(&function).filter(|f| f.over == "set").ok_or_else(unknown)?;
        if !call.actor.clearance.covers(&self.checker.member_need(&ty, &function)) {
            return Err(unknown());
        }
        if !matches!(f.returns.as_str(), "integer" | "decimal" | "money") {
            return Err(Refusal::new("not_a_number", format!("`{measure}` doesn't give a number, so it has no line to cross."), "Watch a measure that gives a number."));
        }
        let unit = f.unit.clone();
        let line = Line::from(args)?.ok_or_else(|| Refusal::new("missing_condition", "Say where the line is.", "Give `above` or `below` with a number."))?;
        let mut conditions = Vec::new();
        let mut words = Vec::new();
        if let Some(filter) = optional_string(args, "filter").map(str::trim).filter(|f| !f.is_empty()) {
            self.watched_filter(call, &ty, filter)?;
            conditions.push(format!("({filter})"));
            words.push(format!("where {filter}"));
        }
        if let Some(days) = args.get("within_days").and_then(Value::as_i64) {
            if !(1..=3660).contains(&days) {
                return Err(Refusal::new("bad_window", "`within_days` is from 1 to 3660.", "Give how many days back to count, such as 90."));
            }
            let dated_by = string_arg(args, "dated_by")?;
            let checked = self.usable(call, &ty, dated_by, "date")?;
            if !matches!(checked.ty, Ty::Date | Ty::Timestamp) {
                return Err(Refusal::new("bad_date_member", format!("`{dated_by}` isn't a date of {ty}."), "Give the date that places each record in time."));
            }
            conditions.push(format!("({dated_by} != null && days_between({dated_by}, today()) <= {days})"));
            words.push(format!("over the last {days} days"));
        }
        let by = optional_string(args, "by").map(str::trim).filter(|b| !b.is_empty()).map(str::to_string);
        let group = args.get("group").filter(|g| !g.is_null()).cloned();
        let mut by_rule = None;
        let mut whose = String::new();
        if let Some(by) = &by {
            let checked = self.usable(call, &ty, by, "group")?;
            if !by.split('.').all(|step| step.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')) {
                return Err(Refusal::new("bad_group", format!("`{by}` can't be watched by."), "Break it down by a value, or a value of a linked record."));
            }
            match group {
                // One group of the breakdown: the records in it, with no breakdown of their own.
                Some(group) => {
                    let (literal, said, named) = self.literal(call, Some(&checked.ty), &group)?;
                    if named.is_none() && !self.group_seen(call, &ty, by, &literal)? {
                        return Err(Refusal::new("unknown_group", "There's no such group that you can read.", "Pick a group the analysis shows you."));
                    }
                    conditions.push(format!("{by} == {literal}"));
                    whose = format!("{said}'s ");
                }
                None => {
                    by_rule = Some(by.clone());
                    whose = format!("a {}'s ", spaced(by.rsplit('.').next().unwrap_or(by)));
                }
            }
        }
        let unit_words = unit.as_deref().map(|u| format!(" {u}")).unwrap_or_default();
        let mut said = format!("Tell me when {whose}{} {}{unit_words}", spaced(&function), line.words());
        if !words.is_empty() {
            said.push_str(&format!(", {}", words.join(", ")));
        }
        said.push('.');
        let mut definition = json!({ "kind": "threshold", "measure": function, "severity": severity, "meaning": format!("A watch on a number: {}", lower_first(&said)) });
        if let Some(by) = &by_rule {
            definition["by"] = json!(by);
        }
        if !conditions.is_empty() {
            definition["where"] = json!(conditions.join(" && "));
        }
        definition[if line.above.is_some() { "above" } else { "below" }] = json!(line.number());
        let group_name = if by_rule.is_some() { format!("_by_{}", by_rule.as_deref().unwrap_or_default().replace('.', "_")) } else { String::new() };
        let name = self.free_rule_name(&ty, &format!("{function}{group_name}_{}", line.name()))?;
        Ok(Drafted {
            about: json!({ "about": "number", "measure": measure, "by": by, "group": args.get("group"), "filter": optional_string(args, "filter"), "within_days": args.get("within_days"), "dated_by": optional_string(args, "dated_by") }),
            ty,
            name,
            definition,
            security: None,
            need: Need::default(),
            said,
        })
    }

    /// Whether any record the person may read is in this group of a breakdown, so a group they name is one they've seen.
    fn group_seen(&mut self, call: &mut Call<'_>, ty: &str, by: &str, literal: &str) -> Result<bool, Refusal> {
        let condition = self.filter_sql(call, ty, &format!("{by} == {literal}"))?;
        let level = call.actor.clearance.level;
        Ok(!self.rows(&format!("SELECT 1 FROM {} r WHERE r._level <= {level} AND {condition} LIMIT 1", table(ty)), &[])?.is_empty())
    }

    /// Drafts the rule a watch asks for, as the person may read what it names. Checking it with the live model, and
    /// starting the change from it, is the manager's, which has the model's folder and the worker (`manager::watch`).
    pub(crate) fn draft_watch(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Drafted, Refusal> {
        if call.actor.kind != "person" {
            return Err(Refusal::new("people_only", "Only a person can watch something.", "Ask the person you work for to watch it."));
        }
        let severity = optional_string(args, "severity").unwrap_or("medium");
        if !["low", "medium", "high"].contains(&severity) {
            return Err(Refusal::new("bad_severity", format!("`{severity}` isn't a severity."), "Use low, medium or high."));
        }
        let mut drafted = match string_arg(args, "about")? {
            "record" => self.draft_record(call, args, severity)?,
            "set" => self.draft_set(call, args, severity)?,
            "number" => self.draft_number(call, args, severity)?,
            other => return Err(Refusal::new("bad_about", format!("`{other}` isn't something to watch."), "Watch a record, a set or a number.")),
        };
        // The rule is kept at the clearance of whoever watched: what it names came from what they read, so it, its
        // signals and its change show only to readers cleared as they are.
        let level = self.compiled.ontology.levels.get(call.actor.clearance.level).cloned();
        let known = &self.compiled.ontology.compartments;
        let compartments: Vec<&String> = call.actor.clearance.compartments.iter().filter(|c| known.contains(c)).collect();
        drafted.security = Some(json!({ "level": level, "compartments": compartments }));
        drafted.need = call.actor.clearance.clone();
        Ok(drafted)
    }

    /// One value of a record, as the person may read it now.
    pub(crate) fn current_value(&mut self, call: &mut Call<'_>, ty: &str, id: &str, value: &str) -> Result<Value, Refusal> {
        let column = self.column(call, ty, "r", value, value, true)?;
        let mut got = self.select_one(call, ty, id, &format!("{ty}/{id}"), std::slice::from_ref(&column))?;
        Ok(got.remove(value).unwrap_or(Value::Null))
    }

    /// The watch tool: drafts the rule, as the person may read what it names, and says what it would be. The manager
    /// calls it through `Engine::call`, so it's on the record, and then starts the change.
    pub(super) fn watch(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        let drafted = self.draft_watch(call, args)?;
        Ok(drafted_json(self, &drafted))
    }

    /// The person's own watches, newest first, with how their change stands.
    pub(super) fn watches(&mut self, call: &mut Call<'_>, _args: &Value) -> Result<Value, Refusal> {
        let rows = self.rows(
            "SELECT w.id, w.said, w.rule, w.change, w.made_at::text, o.state FROM sepia.watches w LEFT JOIN sepia.onboardings o ON o.name = w.change WHERE w.watched_by = $1 ORDER BY w.id DESC LIMIT 50",
            &[&call.actor.id],
        )?;
        let live = |rule: &str| rule.split_once('.').is_some_and(|(ty, name)| self.object_type(ty).is_some_and(|t| t.rules.contains_key(name)));
        let watches: Vec<Value> = rows
            .iter()
            .map(|r| {
                let rule: String = r.get(2);
                let state: Option<String> = r.get(5);
                json!({ "id": r.get::<_, i64>(0), "said": r.get::<_, String>(1), "rule": rule, "change": r.get::<_, Option<String>>(3), "made_at": r.get::<_, String>(4), "state": if live(&rule) { "live".to_string() } else { state.unwrap_or_else(|| "drafted".to_string()) } })
            })
            .collect();
        Ok(json!({ "watches": watches }))
    }
}

/// A sentence with its first letter in lower case, to follow a colon.
pub(crate) fn lower_first(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_lowercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

/// What a watch drafted, as the person who made it may read it.
pub(crate) fn drafted_json(engine: &Engine<'_>, d: &Drafted) -> Value {
    let levels = &engine.compiled.ontology.levels;
    json!({
        "rule": format!("{}.{}", d.ty, d.name),
        "type": d.ty,
        "name": d.name,
        "definition": d.definition,
        "security": d.security,
        "said": d.said,
        "needs": { "level": levels.get(d.need.level), "compartments": d.need.compartments.iter().collect::<Vec<_>>() },
        "about": d.about,
    })
}

/// What reading a drafted rule needs, once it's in the live model: what it reads, joined with its own entry. When the
/// live model can't hold it, what the compiler said.
pub(crate) fn rule_need(live: &Inputs, drafted: &Value) -> Result<Need, String> {
    let (Some(ty), Some(name)) = (drafted["type"].as_str(), drafted["name"].as_str()) else { return Err("The watch didn't say which rule it drafted.".to_string()) };
    let mut document: serde_norway::Value = serde_norway::from_str(&live.ontology).map_err(|e| format!("The live model isn't YAML: {e}"))?;
    let rule: serde_norway::Value = serde_norway::to_value(&drafted["definition"]).map_err(|e| e.to_string())?;
    let of = document.get_mut("object_types").and_then(|t| t.get_mut(ty)).and_then(serde_norway::Value::as_mapping_mut).ok_or_else(|| format!("The live model has no type {ty}."))?;
    if let Some(rules) = of.entry("rules".into()).or_insert_with(|| serde_norway::Value::Mapping(Default::default())).as_mapping_mut() {
        rules.insert(name.into(), rule);
    }
    if !drafted["security"].is_null() {
        let entry: serde_norway::Value = serde_norway::to_value(&drafted["security"]).map_err(|e| e.to_string())?;
        if let Some(security) = of.entry("security".into()).or_insert_with(|| serde_norway::Value::Mapping(Default::default())).as_mapping_mut()
            && let Some(own) = security.entry("rules".into()).or_insert_with(|| serde_norway::Value::Mapping(Default::default())).as_mapping_mut()
        {
            own.insert(name.into(), entry);
        }
    }
    let ontology = serde_norway::to_string(&document).map_err(|e| e.to_string())?;
    let draft = compile_full(&Inputs { ontology, ..live.clone() }).map_err(|outcome| {
        let said: Vec<String> = outcome.errors.iter().take(3).map(|d| format!("{} {}", d.message, d.fix)).collect();
        said.join(" ")
    })?;
    let checker = Checker::new(&draft.ontology, draft.bindings.as_ref(), &draft.profiles);
    checker.run();
    Ok(checker.member_need(ty, name))
}

/// The tools this answers, as the toolkit lists and runs them (see `crate::tools::Tool`).
pub(crate) const TOOLS: &[Tool] = &[
    Tool::listed("watch", Who::People, 220, definition, |e, c, a| e.watch(c, a)),
    Tool::listed("watches", Who::People, 280, watches_definition, |e, c, a| e.watches(c, a)),
];

fn watches_definition() -> Value {
    json!({ "name": "watches", "description": "Lists what you've watched, newest first, and whether each one's rule is drafted, published or live.", "inputSchema": { "type": "object", "properties": {} } })
}
