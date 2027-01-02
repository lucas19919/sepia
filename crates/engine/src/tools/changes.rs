//! Change requests, read at the clearance of a reviewer with Build. A part is shown or counted only for someone cleared
//! for everything in it, in the live model and the draft both. What Sepia wrote about a draft, and what failed or was
//! quarantined, can quote a source, so only someone cleared for everything sees that.

use super::*;
use sepia_ontology::check::{Checker, Need};
use sepia_ontology::model::{Binding, Bindings, Eyes, Link, Property, Rule};
use sepia_ontology::{Compiled, Inputs, compile_full};
use sepia_schema::review::{SHARED, part_need, part_text, parts_of};
use std::collections::BTreeSet;

mod impact;

/// How many published versions the list shows, newest first.
const VERSIONS_SHOWN: i64 = 20;

/// How many types the map shows whole. In a bigger model it's what the change touches and what that links to.
const MOST_ON_THE_MAP: usize = 40;

/// One change, as the store keeps it, without its profile.
pub(crate) struct Stored {
    pub name: String,
    goal: String,
    pub state: String,
    started_at: String,
    changed_at: String,
    ontology: String,
    bindings: String,
    trial: Value,
    summary: String,
    guesses: Value,
    notes: Option<String>,
    samples_allowed_by: Option<String>,
    draft_saw_values: bool,
    pub kind: String,
    starts_from: Option<String>,
    live_ontology: Option<String>,
    live_bindings: Option<String>,
    connectors: Value,
    release: Option<i32>,
    reason: Option<String>,
    wanted: Option<String>,
    widens: Vec<String>,
    added_sources: Value,
    failed: Value,
    started_by: Option<String>,
    started_level: Option<i32>,
    started_compartments: Option<Vec<String>>,
    /// For a change that installs or uninstalls an app: which, and its name, as the store gave it.
    app: Value,
    /// What joined it after it started: the words, the sources, who asked and at what clearance, and where it's got to.
    joined: Value,
}

const STORED: &str = "SELECT name, goal, state, started_at::text, changed_at::text, ontology, bindings, trial, summary, guesses, notes, samples_allowed_by,
        draft_saw_values, COALESCE(seed->>'kind', 'new'), seed->>'version', seed->>'ontology', seed->>'bindings', COALESCE(seed->'connectors', '[]'),
        (seed->>'release')::int, seed->>'reason', seed->>'wanted', COALESCE(seed->'widens', '[]'), CASE WHEN seed IS NULL THEN sources ELSE COALESCE(seed->'added_sources', '[]') END,
        COALESCE(seed->'failed', 'null'), started_by, started_level, started_compartments, COALESCE(seed->'app', 'null'), joined
    FROM sepia.onboardings";

fn stored(r: &postgres::Row) -> Stored {
    Stored {
        name: r.get(0),
        goal: r.get(1),
        state: r.get(2),
        started_at: r.get(3),
        changed_at: r.get(4),
        ontology: r.get(5),
        bindings: r.get(6),
        trial: r.get::<_, Option<Value>>(7).unwrap_or(Value::Null),
        summary: r.get(8),
        guesses: r.get(9),
        notes: r.get(10),
        samples_allowed_by: r.get(11),
        draft_saw_values: r.get(12),
        kind: r.get(13),
        starts_from: r.get(14),
        live_ontology: r.get(15),
        live_bindings: r.get(16),
        connectors: r.get(17),
        release: r.get(18),
        reason: r.get(19),
        wanted: r.get(20),
        widens: r.get::<_, Value>(21).as_array().into_iter().flatten().filter_map(|v| v.as_str().map(str::to_string)).collect(),
        added_sources: r.get(22),
        failed: r.get(23),
        started_by: r.get(24),
        started_level: r.get(25),
        started_compartments: r.get(26),
        app: r.get(27),
        joined: r.get(28),
    }
}

/// One part of a change, as the reader may see it.
pub(crate) struct Seen {
    pub part: String,
    hash: String,
    /// `new`, `changed`, `unchanged` or `removed`, against the live model.
    change: &'static str,
    /// What reading every bit of it needs, in the live model and the draft both.
    pub need: Need,
    lines: Vec<Value>,
    draft: Option<String>,
    live: Option<String>,
}

impl Seen {
    /// Whether this part is something the change does, rather than a part it leaves as it is.
    pub fn is_a_change(&self) -> bool {
        self.change != "unchanged"
    }

    /// Enough of its hash to tell whether it's still what a reviewer was shown.
    pub fn short_hash(&self) -> &str {
        self.hash.get(..16).unwrap_or(&self.hash)
    }

    /// Whether the change takes this part out of the live model, so there's nothing in the draft to approve.
    pub fn is_removed(&self) -> bool {
        self.change == "removed"
    }
}

/// A change compared with the live model it started from.
struct Compared {
    compiles: bool,
    parts: Vec<Seen>,
    /// Each type in the draft, or taken out of the live model, with what reading it needs and what it links to.
    types: Vec<(String, Need, Vec<(String, String)>)>,
}

pub(crate) fn compiled_from(ontology: &str, bindings: &str, connectors: &Value) -> Option<Compiled> {
    if ontology.trim().is_empty() {
        return None;
    }
    let connectors: Vec<(String, String)> = connectors.as_array().into_iter().flatten().filter_map(|c| Some((c[0].as_str()?.to_string(), c[1].as_str()?.to_string()))).collect();
    compile_full(&Inputs { ontology: ontology.to_string(), bindings: Some(bindings.to_string()).filter(|b| !b.trim().is_empty()), connectors }).ok()
}

/// A name in words: `shipped_on` is "Shipped on".
fn words(name: &str) -> String {
    let spaced = name.replace('_', " ");
    let mut chars = spaced.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

fn need_words(levels: &[String], need: &Need) -> String {
    let level = levels.get(need.level).cloned().unwrap_or_else(|| "any level".to_string());
    if need.compartments.is_empty() { level } else { format!("{level}, in {}", need.compartments.iter().cloned().collect::<Vec<_>>().join(" and ")) }
}

fn line(mark: &str, text: impl Into<String>, from: Option<String>) -> Value {
    json!({ "mark": mark, "text": text.into(), "from": from })
}

/// The same line as a row of the comparison: what it's about, what the live model says of it and what the draft says.
/// `about` is a name from the model, or `{ "of": … }` for what every part has, such as who may read it.
fn row(mut line: Value, about: Value, was: Value, now: Value) -> Value {
    line["about"] = about;
    line["was"] = was;
    line["now"] = now;
    line
}

/// What the comparison says every part has, rather than something the model names.
fn of(what: &str) -> Value {
    json!({ "of": what })
}

/// A property's kind, and a choice's values, for the comparison.
fn kind_of(p: &Property) -> Value {
    json!({ "kind": p.ty, "values": p.values.iter().map(|v| words(v)).collect::<Vec<_>>() })
}

/// Two sayings that differ: in their own words when those do, else in how they're worked out.
fn either(was: (&str, String), now: (&str, String)) -> (Value, Value) {
    if was.0 != now.0 { (json!(was.0), json!(now.0)) } else { (json!(was.1), json!(now.1)) }
}

/// A line that adds a field: also its name and its kind, such as `money`, and how many values a choice has, so a small
/// change that only adds fields can be listed as its fields.
fn field_line(name: &str, p: &Property, from: Option<String>) -> Value {
    let mut out = line("+", format!("{}, {}", words(name), lowered(&p.meaning)), from);
    out["field"] = json!({ "name": words(name), "kind": p.ty, "values": p.values.len() });
    row(out, json!(words(name)), Value::Null, kind_of(p))
}

/// A line about one member of a type: what kind of member, its name, and for a link the type it goes to, so a screen can
/// list a type's links and rules beside its fields.
fn member_line(mut line: Value, of: &str, name: &str, to: Option<&str>) -> Value {
    line["member"] = json!({ "of": of, "name": words(name), "to": to });
    line
}

/// Where a binding reads from, as a system and a table: `erp · lief_k`.
fn place(b: &Binding) -> String {
    match &b.from {
        Some(from) => {
            let (source, rest) = from.split_once('.').unwrap_or((from.as_str(), ""));
            format!("{source} · {}", rest.rsplit('.').next().unwrap_or(rest))
        }
        None => format!("{} · a query", b.record_source()),
    }
}

fn bindings_of<'b>(bindings: Option<&'b Bindings>, ty: &str) -> Vec<&'b Binding> {
    bindings.into_iter().flat_map(|b| b.bindings.iter()).filter(|b| b.object_type == ty).collect()
}

/// Where a property's value comes from, in a type's bindings: `erp · lief_k.vers_dat`.
fn value_from(bindings: &[&Binding], property: &str) -> Option<String> {
    bindings.iter().find_map(|b| {
        let c = b.columns.get(property)?;
        Some(match (&c.from, &c.sql) {
            (Some(column), _) => format!("{}.{column}", place(b)),
            _ => format!("{}, worked out in its query", place(b)),
        })
    })
}

/// How a property is read, to tell when that changed: its column, query and map.
fn read_as(bindings: &[&Binding], property: &str) -> String {
    bindings.iter().filter_map(|b| b.columns.get(property)).map(|c| format!("{c:?}")).collect::<Vec<_>>().join("|")
}

/// How a property is read, in words: its column, what its query works out and what its values stand for.
fn read_words(bindings: &[&Binding], property: &str) -> Value {
    let Some(c) = bindings.iter().find_map(|b| b.columns.get(property)) else { return Value::Null };
    let mut said = c.sql.clone().or_else(|| value_from(bindings, property)).unwrap_or_default();
    if !c.map.is_empty() {
        said = format!("{said}: {}", c.map.iter().map(|(from, to)| format!("{from} = {}", words(to))).collect::<Vec<_>>().join(", "));
    }
    json!(said)
}

/// The columns a link is read from, in a type's bindings: `erp · au_k.kd_nr`.
fn link_from(bindings: &[&Binding], link: &str) -> Value {
    bindings.iter().find_map(|b| b.links.get(link).filter(|l| !l.columns.is_empty()).map(|l| json!(format!("{}.{}", place(b), l.columns.join(", "))))).unwrap_or(Value::Null)
}

/// When a rule holds, as it's written.
fn rule_says(r: &Rule) -> String {
    let line = r.above.map(|n| format!("{} > {n}", r.measure.as_deref().unwrap_or_default())).or_else(|| r.below.map(|n| format!("{} < {n}", r.measure.as_deref().unwrap_or_default())));
    let extra = [r.by.as_ref().map(|v| format!("by {v}")), r.filter.as_ref().map(|v| format!("where {v}")), r.value.as_ref().map(|v| format!("worth {v}")), r.severity.clone()];
    r.must.clone().or_else(|| r.when.clone()).into_iter().chain(line).chain(extra.into_iter().flatten()).collect::<Vec<_>>().join(", ")
}

/// How many people approve an action, in words.
fn eyes_words(eyes: Option<&Eyes>) -> String {
    let plain = |n: i64| match n {
        0 => "no approval".to_string(),
        2 => "1 approval".to_string(),
        n => format!("{} approvals", n / 2),
    };
    match eyes {
        None => String::new(),
        Some(Eyes::Fixed(n)) => plain(*n),
        Some(Eyes::ByLevel(by)) => by.iter().map(|(level, n)| format!("{level}: {}", plain(*n))).collect::<Vec<_>>().join(", "),
        Some(Eyes::When(cases)) => cases
            .iter()
            .map(|c| match &c.when {
                Some(when) => format!("when {when}: {}", eyes_words(Some(&c.eyes))),
                None => format!("otherwise: {}", eyes_words(Some(&c.eyes))),
            })
            .collect::<Vec<_>>()
            .join("; "),
    }
}

/// What a kind of rule does, in a few words.
fn rule_kind_words(kind: &str) -> &'static str {
    match kind {
        "invariant" => "a check",
        "threshold" => "a signal when a number crosses a line",
        _ => "a signal",
    }
}

/// A link's row: the type it went to and goes to, and the columns it's read from.
fn link_row(line: Value, bound: &[&Binding], name: &str, was: Option<&Link>, now: Option<&Link>) -> Value {
    let to = |l: Option<&Link>| l.map(|l| json!({ "link": l.to, "many": l.cardinality != "one" })).unwrap_or(Value::Null);
    let (mut before, mut after) = (to(was), to(now));
    if let (Some(w), Some(n)) = (was, now)
        && before == after
    {
        (before, after) = (json!(w.meaning), json!(n.meaning));
    }
    let mut out = row(line, json!(words(name)), before, after);
    if now.is_some() {
        out["read"] = link_from(bound, name);
    }
    out
}

/// The plain diff of a type: what's new, gone or different about each of its parts, with where new values come from.
fn type_lines(levels: &[String], ty: &str, draft: Option<(&Compiled, &Checker<'_>)>, live: Option<(&Compiled, &Checker<'_>)>) -> Vec<Value> {
    let mut out = Vec::new();
    let now = draft.and_then(|(c, _)| c.ontology.object_types.get(ty));
    let was = live.and_then(|(c, _)| c.ontology.object_types.get(ty));
    let Some(t) = now else {
        out.push(row(line("-", "Taken out of the model, with everything read into it. What the store holds of it stays there.", None), of("meaning"), json!(was.map(|w| &w.meaning)), Value::Null));
        return out;
    };
    let (dc, dk) = draft.expect("a draft that has the type");
    let now_bound = bindings_of(dc.bindings.as_ref(), ty);
    let was_bound = live.map(|(c, _)| bindings_of(c.bindings.as_ref(), ty)).unwrap_or_default();
    let need = |k: &Checker<'_>, member: &str| need_words(levels, &k.member_need(ty, member));
    let Some(w) = was else {
        out.push(row(line("+", t.meaning.clone(), None), of("meaning"), Value::Null, json!(t.meaning)));
        for (name, p) in &t.properties {
            out.push(field_line(name, p, value_from(&now_bound, name)));
        }
        for (name, f) in &t.functions {
            out.push(row(member_line(line("+", format!("{}, worked out: {}", words(name), lowered(&f.meaning)), Some("worked out".to_string())), "function", name, None), json!(words(name)), Value::Null, json!(f.meaning)));
        }
        for (name, l) in &t.links {
            out.push(link_row(member_line(line("+", format!("Its {}: {}", words(name).to_lowercase(), lowered(&l.meaning)), Some(format!("a link to {}", l.to))), "link", name, Some(&l.to)), &now_bound, name, None, Some(l)));
        }
        for (name, r) in &t.rules {
            out.push(row(member_line(line("+", format!("{}: {}", words(name), lowered(&r.meaning)), Some(rule_kind_words(&r.kind).to_string())), "rule", name, None), json!(words(name)), Value::Null, json!(r.meaning)));
        }
        let readers = need_words(levels, &dk.read_need(ty));
        out.push(row(line("+", format!("Who may see it: anyone at {readers}"), None), of("readers"), Value::Null, json!({ "needs": readers })));
        return out;
    };
    let (_, lk) = live.expect("a live model that has the type");
    if t.meaning != w.meaning {
        out.push(row(line("~", format!("What it is: {}", t.meaning), None), of("meaning"), json!(w.meaning), json!(t.meaning)));
    }
    let read_now = need_words(levels, &dk.read_need(ty));
    let read_was = need_words(levels, &lk.read_need(ty));
    if read_now != read_was {
        out.push(row(line("~", format!("Who may see it: anyone at {read_now}, where it was {read_was}"), None), of("readers"), json!({ "needs": read_was }), json!({ "needs": read_now })));
    }
    let was_tables: BTreeSet<String> = was_bound.iter().map(|b| place(b)).collect();
    for b in &now_bound {
        if !was_tables.contains(&place(b)) {
            out.push(row(line("+", format!("Read from {}", place(b)), None), of("source"), Value::Null, json!(place(b))));
        }
    }
    let now_tables: BTreeSet<String> = now_bound.iter().map(|b| place(b)).collect();
    for table in was_tables.iter().filter(|t| !now_tables.contains(*t)) {
        out.push(row(line("-", format!("No longer read from {table}"), None), of("source"), json!(table), Value::Null));
    }
    for (name, p) in &t.properties {
        match w.properties.get(name) {
            None => out.push(field_line(name, p, value_from(&now_bound, name))),
            Some(old) => {
                // The choice's values or its kind are one row, on the first line that says something of them.
                let mut kinds = (p.values != old.values || p.ty != old.ty).then(|| (kind_of(old), kind_of(p)));
                let mut kind_row = |l: Value| match kinds.take() {
                    Some((was, now)) => row(l, json!(words(name)), was, now),
                    None => l,
                };
                for value in p.values.iter().filter(|v| !old.values.contains(v)) {
                    out.push(kind_row(line("+", format!("{} can be {}", words(name), words(value)), value_from(&now_bound, name))));
                }
                for value in old.values.iter().filter(|v| !p.values.contains(v)) {
                    out.push(kind_row(line("-", format!("{} can no longer be {}", words(name), words(value)), None)));
                }
                if p.ty != old.ty {
                    out.push(kind_row(line("~", format!("{} is a {} now, where it was a {}", words(name), p.ty, old.ty), None)));
                }
                if p.meaning != old.meaning {
                    out.push(row(line("~", format!("{}: {}", words(name), lowered(&p.meaning)), None), json!(words(name)), json!(old.meaning), json!(p.meaning)));
                }
                if read_as(&now_bound, name) != read_as(&was_bound, name) && p.values == old.values {
                    let (was, now) = (read_words(&was_bound, name), read_words(&now_bound, name));
                    out.push(row(line("~", format!("{} is read differently", words(name)), value_from(&now_bound, name)), json!(words(name)), was, now));
                }
                let (n, o) = (need(dk, name), need(lk, name));
                if n != o {
                    out.push(row(line("~", format!("{} needs {n}, where it needed {o}", words(name)), None), json!(words(name)), json!({ "needs": o }), json!({ "needs": n })));
                }
            }
        }
    }
    for (name, old) in &w.properties {
        if !t.properties.contains_key(name) {
            out.push(row(line("-", format!("{}, {}", words(name), lowered(&old.meaning)), None), json!(words(name)), kind_of(old), Value::Null));
        }
    }
    for (name, f) in &t.functions {
        match w.functions.get(name) {
            None => out.push(row(member_line(line("+", format!("{}, worked out: {}", words(name), lowered(&f.meaning)), Some("worked out".to_string())), "function", name, None), json!(words(name)), Value::Null, json!(f.meaning))),
            Some(old) if old.expression != f.expression || old.meaning != f.meaning => {
                let (was, now) = either((&old.meaning, old.expression.clone()), (&f.meaning, f.expression.clone()));
                out.push(row(line("~", format!("{}, worked out differently: {}", words(name), lowered(&f.meaning)), Some("worked out".to_string())), json!(words(name)), was, now))
            }
            _ => {}
        }
    }
    for (name, old) in w.functions.iter().filter(|(n, _)| !t.functions.contains_key(*n)) {
        out.push(row(line("-", format!("{}, which was worked out", words(name)), None), json!(words(name)), json!(old.meaning), Value::Null));
    }
    for (name, l) in &t.links {
        match w.links.get(name) {
            None => out.push(link_row(member_line(line("+", format!("Its {}: {}", words(name).to_lowercase(), lowered(&l.meaning)), Some(format!("a link to {}", l.to))), "link", name, Some(&l.to)), &now_bound, name, None, Some(l))),
            Some(old) if old.to != l.to || old.cardinality != l.cardinality || old.meaning != l.meaning => {
                out.push(link_row(line("~", format!("Its {}: {}", words(name).to_lowercase(), lowered(&l.meaning)), Some(format!("a link to {}", l.to))), &now_bound, name, Some(old), Some(l)))
            }
            _ => {}
        }
    }
    for (name, old) in w.links.iter().filter(|(n, _)| !t.links.contains_key(*n)) {
        out.push(link_row(line("-", format!("Its {}", words(name).to_lowercase()), None), &now_bound, name, Some(old), None));
    }
    for (name, r) in &t.rules {
        match w.rules.get(name) {
            None => out.push(row(member_line(line("+", format!("{}: {}", words(name), lowered(&r.meaning)), Some(rule_kind_words(&r.kind).to_string())), "rule", name, None), json!(words(name)), Value::Null, json!(r.meaning))),
            Some(old) if old.when != r.when || old.must != r.must || old.meaning != r.meaning || old.severity != r.severity || old.measure != r.measure || old.by != r.by || old.filter != r.filter || old.above != r.above || old.below != r.below || old.value != r.value => {
                let (was, now) = either((&old.meaning, rule_says(old)), (&r.meaning, rule_says(r)));
                out.push(row(line("~", format!("{}: {}", words(name), lowered(&r.meaning)), None), json!(words(name)), was, now))
            }
            _ => {}
        }
    }
    for (name, old) in w.rules.iter().filter(|(n, _)| !t.rules.contains_key(*n)) {
        out.push(row(line("-", words(name), None), json!(words(name)), json!(old.meaning), Value::Null));
    }
    if format!("{:?}", t.security.raise) != format!("{:?}", w.security.raise) {
        out.push(row(line("~", "Which of its records are kept from people below their level changed", None), of("kept"), Value::Null, Value::Null));
    }
    if out.is_empty() {
        out.push(row(line("~", "How it's written changed, with nothing a person reads differently", None), of("written"), Value::Null, Value::Null));
    }
    out
}

/// The plain diff of an action: what it reads first, who may run and approve it, and what it does.
fn action_lines(levels: &[String], ty: &str, action: &str, draft: Option<(&Compiled, &Checker<'_>)>, live: Option<(&Compiled, &Checker<'_>)>) -> Vec<Value> {
    let now = draft.and_then(|(c, _)| c.ontology.object_types.get(ty)).and_then(|t| t.actions.get(action));
    let was = live.and_then(|(c, _)| c.ontology.object_types.get(ty)).and_then(|t| t.actions.get(action));
    let mut out = Vec::new();
    let (Some(a), Some((dc, dk))) = (now, draft) else {
        out.push(row(line("-", "Taken out of the model, so nobody can do it any more", None), of("meaning"), json!(was.map(|w| &w.meaning)), Value::Null));
        return out;
    };
    let run_now = need_words(levels, &dk.run_need(ty, action));
    let eyes = |c: &Compiled| eyes_words(c.ontology.object_types.get(ty).and_then(|t| t.security.actions.get(action)).map(|s| &s.eyes));
    let Some(w) = was else {
        out.push(row(line("+", a.meaning.clone(), None), of("meaning"), Value::Null, json!(a.meaning)));
        if !a.context.is_empty() {
            out.push(row(line("+", format!("Reads {} before it's done", a.context.join(", ")), Some("what it reads first".to_string())), of("first"), Value::Null, json!(a.context.join(", "))));
        }
        out.push(row(line("+", format!("Who may do it: anyone at {run_now}"), None), of("runners"), Value::Null, json!({ "needs": run_now })));
        out.push(row(line("+", format!("Who approves it: {}", eyes(dc)), None), of("approval"), Value::Null, json!(eyes(dc))));
        return out;
    };
    let (lc, lk) = live.expect("a live model that has the action");
    if a.meaning != w.meaning {
        out.push(row(line("~", a.meaning.clone(), None), of("meaning"), json!(w.meaning), json!(a.meaning)));
    }
    if a.use_when != w.use_when {
        out.push(row(line("~", format!("When to do it: {}", lowered(&a.use_when)), None), of("when"), json!(w.use_when), json!(a.use_when)));
    }
    for read in a.context.iter().filter(|c| !w.context.contains(c)) {
        out.push(row(line("+", format!("Reads {read} before it's done"), Some("what it reads first".to_string())), of("first"), Value::Null, json!(read)));
    }
    for read in w.context.iter().filter(|c| !a.context.contains(c)) {
        out.push(row(line("-", format!("No longer reads {read} first"), None), of("first"), json!(read), Value::Null));
    }
    let run_was = need_words(levels, &lk.run_need(ty, action));
    if run_now != run_was {
        out.push(row(line("~", format!("Who may do it: anyone at {run_now}, where it was {run_was}"), None), of("runners"), json!({ "needs": run_was }), json!({ "needs": run_now })));
    }
    if eyes(dc) != eyes(lc) {
        out.push(row(line("~", "Who approves it changed", None), of("approval"), json!(eyes(lc)), json!(eyes(dc))));
    }
    if format!("{:?}{:?}{:?}", a.effects, a.on_done, a.params) != format!("{:?}{:?}{:?}", w.effects, w.on_done, w.params) {
        out.push(row(line("~", "What it does changed", None), of("does"), Value::Null, Value::Null));
    }
    if out.is_empty() {
        out.push(row(line("~", "How it's written changed, with nothing a person reads differently", None), of("written"), Value::Null, Value::Null));
    }
    out
}

/// The plain diff of what the types share: sources, compartments and kinds of document.
fn shared_lines(levels: &[String], draft: Option<(&Compiled, &Checker<'_>)>, live: Option<(&Compiled, &Checker<'_>)>) -> Vec<Value> {
    let mut out = Vec::new();
    let Some((dc, dk)) = draft else { return out };
    let sources = |c: &Compiled| c.bindings.as_ref().map(|b| b.sources.iter().map(|(n, s)| (n.clone(), s.connector.clone())).collect::<Vec<_>>()).unwrap_or_default();
    let (now, was) = (sources(dc), live.map(|(c, _)| sources(c)).unwrap_or_default());
    for (name, connector) in now.iter().filter(|s| !was.iter().any(|w| w.0 == s.0)) {
        let login = Some(format!("its login is SEPIA_SOURCE_{}_DSN", name.to_uppercase()));
        out.push(row(line("+", format!("Reads {name}, with the {connector} connector"), login), of("source"), Value::Null, json!(format!("{name} · {connector}"))));
    }
    for (name, connector) in was.iter().filter(|w| !now.iter().any(|s| s.0 == w.0)) {
        out.push(row(line("-", format!("No longer reads {name}"), None), of("source"), json!(format!("{name} · {connector}")), Value::Null));
    }
    let compartments = |c: &Compiled| c.ontology.compartments.clone();
    let (cn, cw) = (compartments(dc), live.map(|(c, _)| compartments(c)).unwrap_or_default());
    for c in cn.iter().filter(|c| !cw.contains(c)) {
        out.push(row(line("+", format!("A compartment, {c}"), None), of("compartment"), Value::Null, json!(words(c))));
    }
    for c in cw.iter().filter(|c| !cn.contains(c)) {
        out.push(row(line("-", format!("The compartment {c}"), None), of("compartment"), json!(words(c)), Value::Null));
    }
    for (name, kind) in &dc.ontology.documents {
        let now = need_words(levels, &dk.need_of(&kind.read));
        match live.and_then(|(c, k)| c.ontology.documents.get(name).map(|was| need_words(levels, &k.need_of(&was.read)))) {
            None => out.push(row(line("+", format!("Documents of the kind {}, for anyone at {now}", words(name).to_lowercase()), None), json!(words(name)), Value::Null, json!({ "needs": now }))),
            Some(was) if was != now => out.push(row(line("~", format!("Documents of the kind {} need {now}, where they needed {was}", words(name).to_lowercase()), None), json!(words(name)), json!({ "needs": was }), json!({ "needs": now }))),
            _ => {}
        }
    }
    if out.is_empty() {
        out.push(row(line("~", "How it's written changed, with nothing a person reads differently", None), of("written"), Value::Null, Value::Null));
    }
    out
}

fn lowered(meaning: &str) -> String {
    let trimmed = meaning.trim().trim_end_matches('.');
    let mut chars = trimmed.chars();
    match (chars.next(), chars.next()) {
        // "A parcel we sent" becomes "a parcel we sent", but "SAP's number" stays as it is.
        (Some(first), Some(second)) if first.is_uppercase() && second.is_lowercase() => first.to_lowercase().collect::<String>() + &trimmed[first.len_utf8()..],
        _ => trimmed.to_string(),
    }
}

/// Compares a change's draft with the live model it started from, part by part.
fn compare(s: &Stored, levels: &[String]) -> Compared {
    let draft = compiled_from(&s.ontology, &s.bindings, &s.connectors);
    let live = match (&s.live_ontology, &s.live_bindings) {
        (Some(o), Some(b)) => compiled_from(o, b, &s.connectors),
        _ => None,
    };
    let dk = draft.as_ref().map(|c| {
        let k = Checker::from_compiled(&c);
        k
    });
    let lk = live.as_ref().map(|c| {
        let k = Checker::from_compiled(&c);
        k
    });
    let d = draft.as_ref().zip(dk.as_ref());
    let l = live.as_ref().zip(lk.as_ref());
    let drafted = if s.ontology.trim().is_empty() { Vec::new() } else { parts_of(&s.ontology, &s.bindings).unwrap_or_default() };
    let live_parts: Vec<(String, String)> = match (&s.live_ontology, &s.live_bindings) {
        (Some(o), Some(b)) => parts_of(o, b).unwrap_or_default(),
        _ => Vec::new(),
    };
    let mut parts = Vec::new();
    let top = Need { level: levels.len().saturating_sub(1), compartments: BTreeSet::new() };
    let needed = |part: &str| {
        let mut need = Need::default();
        let mut known = false;
        for k in [dk.as_ref(), lk.as_ref()].into_iter().flatten() {
            if let Some(n) = part_need(k, part) {
                need.join(&n);
                known = true;
            }
        }
        // A part neither side can say what it needs is only for whoever is cleared for everything.
        if !known {
            need = top.clone();
            if let Some(c) = draft.as_ref().or(live.as_ref()) {
                need.compartments.extend(c.ontology.compartments.iter().cloned());
            }
        }
        need
    };
    let lines_of = |part: &str| -> Vec<Value> {
        if part == SHARED {
            shared_lines(levels, d, l)
        } else if let Some((ty, action)) = part.split_once('.') {
            action_lines(levels, ty, action, d, l)
        } else {
            type_lines(levels, part, d, l)
        }
    };
    for (part, hash) in &drafted {
        let change = match live_parts.iter().find(|(p, _)| p == part) {
            None => "new",
            Some((_, h)) if h == hash => "unchanged",
            Some(_) => "changed",
        };
        let need = needed(part);
        let lines = if change == "unchanged" { Vec::new() } else { lines_of(part) };
        let draft_text = (change != "unchanged").then(|| part_text(&s.ontology, &s.bindings, part)).flatten();
        let live_text = (change == "changed").then(|| part_text(s.live_ontology.as_deref().unwrap_or_default(), s.live_bindings.as_deref().unwrap_or_default(), part)).flatten();
        parts.push(Seen { part: part.clone(), hash: hash.clone(), change, need, lines, draft: draft_text, live: live_text });
    }
    if !drafted.is_empty() {
        for (part, hash) in live_parts.iter().filter(|(p, _)| !drafted.iter().any(|(d, _)| d == p)) {
            let need = needed(part);
            let live_text = part_text(s.live_ontology.as_deref().unwrap_or_default(), s.live_bindings.as_deref().unwrap_or_default(), part);
            parts.push(Seen { part: part.clone(), hash: hash.clone(), change: "removed", need, lines: lines_of(part), draft: None, live: live_text });
        }
    }
    let mut types = Vec::new();
    if let Some((c, k)) = d {
        for (name, t) in &c.ontology.object_types {
            let mut need = k.read_need(name);
            if let Some(lk) = lk.as_ref().filter(|lk| lk.ont.object_types.contains_key(name)) {
                need.join(&lk.read_need(name));
            }
            types.push((name.clone(), need, t.links.iter().map(|(n, l)| (n.clone(), l.to.clone())).collect()));
        }
    }
    if let Some((c, k)) = l {
        let drafted: BTreeSet<String> = types.iter().map(|(t, _, _)| t.clone()).collect();
        for (name, t) in c.ontology.object_types.iter().filter(|(n, _)| !drafted.contains(*n)) {
            types.push((name.clone(), k.read_need(name), t.links.iter().map(|(n, l)| (n.clone(), l.to.clone())).collect()));
        }
    }
    Compared { compiles: draft.is_some(), parts, types }
}

/// A part's name in words: "Deliveries", or "Send reminder, on invoices".
fn part_words(part: &str) -> String {
    if part == SHARED {
        return "What the types share".to_string();
    }
    match part.split_once('.') {
        Some((ty, action)) => format!("{}, on {}", words(action), plural_words(ty).to_lowercase()),
        None => plural_words(part),
    }
}

/// A type's name as a plural in words: `OrderLine` is "Order lines".
pub(super) fn plural_words(ty: &str) -> String {
    let mut spaced = String::new();
    for (i, c) in ty.chars().enumerate() {
        if c.is_uppercase() && i > 0 {
            spaced.push(' ');
            spaced.extend(c.to_lowercase());
        } else {
            spaced.push(c);
        }
    }
    if spaced.ends_with('y') && !spaced.ends_with("ay") && !spaced.ends_with("ey") && !spaced.ends_with("oy") {
        format!("{}ies", &spaced[..spaced.len() - 1])
    } else if spaced.ends_with('s') || spaced.ends_with("sh") || spaced.ends_with("ch") || spaced.ends_with('x') {
        format!("{spaced}es")
    } else {
        format!("{spaced}s")
    }
}

/// A published version, as `sepia.model_releases` keeps it, without its files.
struct Release {
    number: i32,
    version: String,
    change: Option<String>,
    kind: String,
    published_by: Option<String>,
    published_at: String,
    rolls_back_to: Option<i32>,
}

const RELEASE: &str = "SELECT number, version, change, kind, published_by, published_at::text, rolls_back_to FROM sepia.model_releases";

/// The sources a change adds, by name, with those that joined it and aren't in it yet.
fn source_names(s: &Stored) -> Vec<String> {
    let names = |list: &Value| -> Vec<String> { list.as_array().into_iter().flatten().filter_map(|s| s["name"].as_str().map(str::to_string)).collect() };
    let mut all = names(&s.added_sources);
    for j in s.joined.as_array().into_iter().flatten() {
        for name in names(&j["sources"]) {
            if !all.contains(&name) {
                all.push(name);
            }
        }
    }
    all
}

fn release(r: &postgres::Row) -> Release {
    Release { number: r.get(0), version: r.get(1), change: r.get(2), kind: r.get(3), published_by: r.get(4), published_at: r.get(5), rolls_back_to: r.get(6) }
}

impl<'a> Engine<'a> {
    pub(super) fn not_a_model_manager() -> Refusal {
        Refusal::new(
            "not_a_model_manager",
            "Changes to the model are for people who look after it, which their role says by giving them Build.",
            "Ask whoever manages Sepia for a role with Build, if the model is your job.",
        )
    }

    pub(crate) fn stored_change(&mut self, name: &str) -> Result<Option<Stored>, Refusal> {
        Ok(self.rows(&format!("{STORED} WHERE name = $1"), &[&name])?.first().map(stored))
    }

    /// What a change is called, for someone who looks after the model, as Changes lists it, or nothing if Changes
    /// wouldn't list it for them: none of its parts are theirs to read. Background work about it is shown the same way.
    pub(crate) fn change_seen(&mut self, call: &mut Call<'_>, name: &str) -> Result<Option<String>, Refusal> {
        let Some(s) = self.stored_change(name)? else { return Ok(None) };
        let levels = self.compiled.ontology.levels.clone();
        let compared = compare(&s, &levels);
        let changed: Vec<&Seen> = compared.parts.iter().filter(|p| p.change != "unchanged").collect();
        if !changed.is_empty() && !changed.iter().any(|p| call.actor.clearance.covers(&p.need)) {
            call.withheld.push(format!("change:{}", s.name));
            return Ok(None);
        }
        Ok(Some(self.title(call, &s).0))
    }

    /// Each part of a change with what reading it needs, for deciding who may approve it.
    pub(crate) fn change_parts(&mut self, name: &str) -> Result<Vec<Seen>, Refusal> {
        let levels = self.compiled.ontology.levels.clone();
        Ok(self.stored_change(name)?.map(|s| compare(&s, &levels).parts).unwrap_or_default())
    }

    /// The words people described a change in, each if the reader is cleared for what its writer was: whoever started it,
    /// and whoever added to it since.
    fn described(&self, call: &Call<'_>, s: &Stored) -> Option<String> {
        let words = match s.kind.as_str() {
            "grow" => s.wanted.clone().unwrap_or_else(|| s.goal.clone()),
            "new" => s.goal.clone(),
            _ => return None,
        };
        let started = self.may_read_words(call, s.started_by.as_deref(), s.started_level, s.started_compartments.clone().unwrap_or_default()).then_some(words);
        let all: Vec<String> = started.into_iter().chain(s.joined.as_array().into_iter().flatten().filter_map(|j| self.joined_words(call, j))).collect();
        (!all.is_empty()).then(|| all.join("\n"))
    }

    /// Whether the reader may read words somebody wrote at a clearance. Sepia's own words and those from the command
    /// line have no writer's clearance, so they're for whoever is cleared for everything.
    fn may_read_words(&self, call: &Call<'_>, by: Option<&str>, level: Option<i32>, compartments: Vec<String>) -> bool {
        let writer = match level {
            Some(level) => Need { level: level.max(0) as usize, compartments: compartments.into_iter().collect() },
            None => Need { level: self.compiled.ontology.levels.len().saturating_sub(1), compartments: self.compiled.ontology.compartments.iter().cloned().collect() },
        };
        call.actor.clearance.covers(&writer) || by == Some(call.actor.id.as_str())
    }

    /// What someone who added to a change asked for, if the reader may read it.
    fn joined_words(&self, call: &Call<'_>, joined: &Value) -> Option<String> {
        let compartments = joined["compartments"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
        let level = joined["level"].as_i64().map(|l| l as i32);
        self.may_read_words(call, joined["by"].as_str(), level, compartments).then(|| joined["goal"].as_str().map(str::to_string)).flatten()
    }

    /// What a change is called, in words the reader may read.
    fn title(&self, call: &Call<'_>, s: &Stored) -> (String, bool) {
        if let Some(words) = self.described(call, s) {
            let first = words.lines().next().unwrap_or_default().trim();
            let short: String = first.chars().take(90).collect();
            return (if short.len() < first.len() { format!("{}…", short.trim_end()) } else { short }, false);
        }
        let title = match s.kind.as_str() {
            "rollback" => format!("Roll back to version {}", s.release.unwrap_or(0)),
            "fix" => match s.failed["quarantine"].as_str() {
                Some(ty) if self.can_read_type(call.actor, ty) => format!("Fix the {} waiting in quarantine", plural_words(ty).to_lowercase()),
                Some(_) => "Fix rows waiting in quarantine".to_string(),
                None => "Fix the sync that stopped".to_string(),
            },
            "grow" => "Grow the model".to_string(),
            "add" => "Add types Sepia keeps".to_string(),
            // The app's name is the pack's own, which says nothing about the firm's records.
            "app" => match (s.app["name"].as_str(), s.app["uninstall"].is_string()) {
                (Some(name), _) if s.app["edit_views"].is_string() => format!("Change {name}'s tabs"),
                (Some(name), _) if s.app["update"].is_string() => format!("Update {name}"),
                (Some(name), false) => format!("Install {name}"),
                (Some(name), true) => format!("Uninstall {name}"),
                (None, _) => "Install or uninstall an app".to_string(),
            },
            _ => "A new model".to_string(),
        };
        (title, matches!(s.kind.as_str(), "grow" | "new"))
    }

    /// How a change started, in one word, as `how` says, or from gaps agents reported.
    fn how_it_started(&mut self, s: &Stored) -> &'static str {
        if s.kind == "grow" && super::gaps::started_from_gaps(self, &s.name) { "gap" } else { Self::how(s) }
    }

    /// How a change started, in one word: in words, from a problem, by adding a source, as a rollback, from a watch, by
    /// adding types Sepia keeps, or by installing or uninstalling an app.
    fn how(s: &Stored) -> &'static str {
        match s.kind.as_str() {
            "fix" => "problem",
            "rollback" => "rollback",
            "watch" => "watch",
            "add" => "types",
            "app" => "app",
            "grow" if s.added_sources.as_array().is_some_and(|a| !a.is_empty()) => "source",
            "grow" => "words",
            _ => "source",
        }
    }

    fn releases(&mut self) -> Result<Vec<Release>, Refusal> {
        Ok(self.rows(&format!("{RELEASE} ORDER BY number DESC LIMIT $1"), &[&VERSIONS_SHOWN])?.iter().map(release).collect())
    }

    /// The number of the version a change started from, if one was kept.
    fn release_of(&mut self, version: &str) -> Result<Option<i32>, Refusal> {
        Ok(self.rows("SELECT max(number) FROM sepia.model_releases WHERE version = $1", &[&version])?.first().and_then(|r| r.get(0)))
    }

    /// Every change being drafted or waiting for review, and the versions published, newest first, for Build's Model
    /// tab. A change none of whose parts the reader may read isn't listed.
    pub(super) fn changes(&mut self, call: &mut Call<'_>, _args: &Value) -> Result<Value, Refusal> {
        if !self.looks_after_the_model(call)? {
            return Err(Self::not_a_model_manager());
        }
        let levels = self.compiled.ontology.levels.clone();
        let open: Vec<Stored> = self.rows(&format!("{STORED} WHERE state NOT IN ('published', 'abandoned') ORDER BY changed_at DESC"), &[])?.iter().map(stored).collect();
        let mut waiting = Vec::new();
        for s in &open {
            let compared = compare(s, &levels);
            let changed: Vec<&Seen> = compared.parts.iter().filter(|p| p.change != "unchanged").collect();
            let mine: Vec<&&Seen> = changed.iter().filter(|p| call.actor.clearance.covers(&p.need)).collect();
            if !changed.is_empty() && mine.is_empty() {
                call.withheld.push(format!("change:{}", s.name));
                continue;
            }
            let approved = self.approved(&s.name)?;
            let reviewed = mine.iter().filter(|p| approved.iter().any(|(part, hash)| *part == p.part && *hash == p.hash)).count();
            let running = !self.rows("SELECT 1 FROM sepia.pipeline_runs WHERE about = $1 AND finished_at IS NULL", &[&s.name])?.is_empty();
            let (title, generic) = self.title(call, s);
            let how = self.how_it_started(s);
            waiting.push(json!({
                "name": s.name,
                "title": title,
                "title_withheld": generic,
                "kind": s.kind,
                "how": how,
                "state": s.state,
                "started_by": s.started_by,
                // The AI that drafted it, if one did, as Changes shows it beside its starter.
                "drafted_with": crate::build::drafted(self, &s.name).1,
                "started_at": s.started_at,
                "changed_at": s.changed_at,
                "sources": source_names(s),
                "parts": mine.len(),
                "reviewed": reviewed,
                "working": running,
            }));
        }
        let live = self.compiled.version.clone();
        let releases = self.releases()?;
        let latest = releases.first().map(|r| r.number);
        let mut versions = Vec::new();
        for r in &releases {
            let s = match &r.change {
                Some(change) => self.stored_change(change)?,
                None => None,
            };
            let (title, generic) = match &s {
                Some(s) => self.title(call, s),
                None => (if r.number == 1 { "The first model".to_string() } else { "A model written by hand".to_string() }, false),
            };
            versions.push(json!({
                "number": r.number,
                "change": r.change,
                "title": title,
                "title_withheld": generic,
                "kind": r.kind,
                "published_by": r.published_by,
                "published_at": r.published_at,
                "rolls_back_to": r.rolls_back_to,
                "live": Some(r.number) == latest && r.version == live,
                "latest": Some(r.number) == latest,
            }));
        }
        Ok(json!({ "waiting": waiting, "versions": versions, "top": levels.last(), "may_start_new": crate::manager::may_manage(self, call.actor) }))
    }

    /// Which parts of a change are approved, and of which hash.
    fn approved(&mut self, name: &str) -> Result<Vec<(String, String)>, Refusal> {
        Ok(self.rows("SELECT part, hash FROM sepia.onboarding_reviews WHERE name = $1", &[&name])?.iter().map(|r| (r.get(0), r.get(1))).collect())
    }

    /// One change, in plain words, as far as the reader may read it.
    pub(super) fn change(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        if !self.looks_after_the_model(call)? {
            return Err(Self::not_a_model_manager());
        }
        let name = string_arg(args, "name")?;
        let Some(s) = self.stored_change(name)? else {
            return Err(Refusal::new("not_found", "There's no such change.", "Pick one from Build's model tab."));
        };
        let levels = self.compiled.ontology.levels.clone();
        let everything = crate::manager::may_manage(self, call.actor);
        let compared = compare(&s, &levels);
        let changed_total = compared.parts.iter().filter(|p| p.change != "unchanged").count();
        let can = |p: &Seen| call.actor.clearance.covers(&p.need);
        let mine: Vec<&Seen> = compared.parts.iter().filter(|p| can(p)).collect();
        if changed_total > 0 && !mine.iter().any(|p| p.change != "unchanged") {
            call.withheld.push(format!("change:{name}"));
            return Err(Refusal::new("not_found", "There's no such change.", "Pick one from Build's model tab."));
        }
        for p in compared.parts.iter().filter(|p| !can(p)) {
            call.withheld.push(format!("change:{name}:{}", p.part));
        }
        let reviews: Vec<(String, String, String, String, Option<String>)> = self
            .rows("SELECT part, hash, reviewed_by, reviewed_at::text, carried_from FROM sepia.onboarding_reviews WHERE name = $1", &[&name])?
            .iter()
            .map(|r| (r.get(0), r.get(1), r.get(2), r.get(3), r.get(4)))
            .collect();
        let mut carried_numbers: Vec<(String, Option<i32>)> = Vec::new();
        for (_, _, _, _, from) in &reviews {
            if let Some(v) = from
                && !carried_numbers.iter().any(|(c, _)| c == v)
            {
                let n = self.release_of(v)?;
                carried_numbers.push((v.clone(), n));
            }
        }
        let mut parts = Vec::new();
        for p in &mine {
            let review = match reviews.iter().find(|r| r.0 == p.part) {
                Some(r) if r.1 == p.hash => json!({ "state": "approved", "by": r.2, "at": r.3, "kept_from": r.4.as_ref().map(|v| carried_numbers.iter().find(|(c, _)| c == v).and_then(|(_, n)| *n)) }),
                Some(r) => json!({ "state": "changed_since_approval", "by": r.2 }),
                None if p.change == "removed" => json!({ "state": "removed" }),
                None => json!({ "state": "not_reviewed" }),
            };
            let (ty, action) = match p.part.split_once('.') {
                Some((t, a)) => (Some(t), Some(a)),
                None if p.part == SHARED => (None, None),
                None => (Some(p.part.as_str()), None),
            };
            // The trial counted every row, raised ones included, so its counts are only for whoever is cleared for
            // everything, as the quarantine is.
            let tried = match (ty, action) {
                (Some(t), None) if everything => s.trial["types"].get(t).map(|seen| json!({ "records": seen["records"], "quarantined": seen["quarantined"] })),
                _ => None,
            };
            parts.push(json!({
                "part": p.part,
                "hash": p.short_hash(),
                "name": part_words(&p.part),
                "kind": if p.part == SHARED { "shared" } else if action.is_some() { "action" } else { "type" },
                "type": ty,
                "change": p.change,
                "review": review,
                "widens": s.widens.contains(&p.part),
                "needs": need_words(&levels, &p.need),
                "lines": p.lines,
                "written": { "draft": p.draft, "live": p.live },
                "tried": tried,
            }));
        }
        // The map: every type the reader may read, or in a big model those the change touches and what they link to.
        let touched: BTreeSet<String> = mine.iter().filter(|p| p.change != "unchanged").map(|p| p.part.split('.').next().unwrap_or_default().to_string()).filter(|t| t != SHARED).collect();
        // A type the change does something to that the reader can't see isn't drawn, so the map says nothing of it.
        let hidden: BTreeSet<String> = compared.parts.iter().filter(|p| p.is_a_change() && !can(p)).map(|p| p.part.split('.').next().unwrap_or_default().to_string()).collect();
        let readable = |name: &str, need: &Need| call.actor.clearance.covers(need) && !hidden.contains(name);
        let mut map_types = Vec::new();
        let mut map_links = Vec::new();
        let mut on_map: BTreeSet<String> = touched.clone();
        let whole = !touched.is_empty() && compared.types.len() <= MOST_ON_THE_MAP;
        for (t, _, links) in &compared.types {
            if whole {
                on_map.insert(t.clone());
            } else if touched.contains(t) {
                for (_, to) in links {
                    on_map.insert(to.clone());
                }
            } else if links.iter().any(|(_, to)| touched.contains(to)) {
                on_map.insert(t.clone());
            }
        }
        for (t, need, links) in &compared.types {
            if !on_map.contains(t) || !readable(t, need) {
                continue;
            }
            let change = mine.iter().find(|p| p.part == *t).map(|p| p.change).unwrap_or(if mine.iter().any(|p| p.part.starts_with(&format!("{t}.")) && p.change != "unchanged") { "changed" } else { "unchanged" });
            let records = s.trial["types"].get(t).and_then(|seen| seen["records"].as_i64()).filter(|_| everything);
            map_types.push(json!({ "name": t, "change": change, "records": records }));
            for (link, to) in links {
                if on_map.contains(to) && compared.types.iter().any(|(n, need, _)| n == to && readable(n, need)) {
                    map_links.push(json!({ "from": t, "to": to, "name": link, "new": change == "new" || mine.iter().any(|p| p.part == *t && p.lines.iter().any(|l| l["mark"] == "+" && l["from"].as_str().is_some_and(|f| f.starts_with("a link to")))) }));
                }
            }
        }

        // Where it's got to.
        let runs: Vec<(String, String, String, Option<String>, Option<bool>, Option<Value>)> = self
            .rows("SELECT kind, started_by, started_at::text, finished_at::text, ok, result FROM sepia.pipeline_runs WHERE about = $1 ORDER BY id", &[&name])?
            .iter()
            .map(|r| (r.get(0), r.get(1), r.get(2), r.get(3), r.get(4), r.get(5)))
            .collect();
        let working = runs.iter().rev().find(|r| r.3.is_none()).map(|r| json!({ "step": r.0, "by": r.1, "since": r.2 }));
        let failed = runs.last().filter(|r| r.4 == Some(false)).map(|r| {
            // What stopped it can quote a source, so its words are only for whoever is cleared for everything.
            let said = everything.then(|| r.5.as_ref().map(|v| v["errors"].clone())).flatten();
            json!({ "step": r.0, "at": r.3, "said": said })
        });
        let drafted_at = runs.iter().rev().find(|r| r.0 == "draft" && r.4 == Some(true)).and_then(|r| r.3.clone());
        let drafted_by = runs.iter().rev().find(|r| r.0 == "draft" && r.4 == Some(true)).map(|r| r.1.clone());
        let starts_from = match &s.starts_from {
            Some(v) => self.release_of(v)?,
            None => None,
        };
        let published = self.rows(&format!("{RELEASE} WHERE change = $1 ORDER BY number DESC LIMIT 1"), &[&name])?.first().map(release);
        let latest = self.rows(&format!("{RELEASE} ORDER BY number DESC LIMIT 1"), &[])?.first().map(release);
        let mut out_published = Value::Null;
        let mut rolled_back = Value::Null;
        let mut roll_back = Value::Null;
        if let Some(r) = &published {
            let followed: Option<String> = self.rows("SELECT min(started_at)::text FROM sepia.syncs WHERE version = $1 AND started_at >= $2::text::timestamptz", &[&r.version, &r.published_at])?.first().and_then(|row| row.get(0));
            let is_latest = latest.as_ref().is_some_and(|l| l.number == r.number);
            out_published = json!({
                "number": r.number,
                "by": r.published_by,
                "at": r.published_at,
                "store_followed_at": followed,
                "live": is_latest && r.version == self.compiled.version,
                "rolls_back_to": r.rolls_back_to,
            });
            let next = self.rows(&format!("{RELEASE} WHERE number = $1"), &[&(r.number + 1)])?.first().map(release);
            if let Some(next) = next.filter(|n| n.rolls_back_to.is_some_and(|to| to < r.number)) {
                let followed: Option<String> = self.rows("SELECT min(started_at)::text FROM sepia.syncs WHERE version = $1 AND started_at >= $2::text::timestamptz", &[&next.version, &next.published_at])?.first().and_then(|row| row.get(0));
                rolled_back = json!({ "number": next.number, "to": next.rolls_back_to, "by": next.published_by, "at": next.published_at, "change": next.change, "store_followed_at": followed });
            }
            if is_latest && r.number > 1 {
                roll_back = json!({ "to": r.number - 1 });
            }
        }
        let pending_rollback: Option<String> = if roll_back.is_null() {
            None
        } else {
            self.rows("SELECT name FROM sepia.onboardings WHERE seed->>'kind' = 'rollback' AND state NOT IN ('published', 'abandoned') ORDER BY started_at DESC LIMIT 1", &[])?.first().map(|r| r.get(0))
        };

        // What happened, newest first. An approval of a part the reader can't read isn't on it.
        let mut history: Vec<(String, Value)> = Vec::new();
        let who = s.started_by.clone().unwrap_or_else(|| crate::health::SEPIA.to_string());
        let how = self.how_it_started(&s);
        let started = match how {
            "gap" => "started it from what agents couldn't find in the model",
            "words" => "described it in words",
            "problem" => "started it from a problem with the data",
            "rollback" => "asked to roll the model back",
            "watch" => "watched something, and Sepia wrote the rule from it",
            "types" => "added types Sepia keeps, which no source fills",
            "app" if s.app["edit_views"].is_string() => "changed an app's tabs from its settings",
            "app" if s.app["update"].is_string() => "updated an app from Build's Apps",
            "app" => "installed or uninstalled an app from Build's Apps",
            _ => "started it by adding a source",
        };
        history.push((s.started_at.clone(), json!({ "who": who, "what": started })));
        for j in s.joined.as_array().into_iter().flatten() {
            let Some(at) = j["at"].as_str() else { continue };
            let names: Vec<&str> = j["sources"].as_array().into_iter().flatten().filter_map(|s| s["name"].as_str()).collect();
            let what = if names.is_empty() { "asked for more in it".to_string() } else { format!("added {} to it", names.join(", ")) };
            history.push((at.to_string(), json!({ "who": j["by"], "what": what })));
        }
        for r in &runs {
            let what = match (r.0.as_str(), r.4) {
                ("profile", Some(true)) => "read the sources again, on this machine",
                ("profile", Some(false)) => "couldn't read the sources",
                ("draft", Some(true)) => "drafted it from the live model, and tried it on the real data",
                ("draft", Some(false)) => "didn't finish drafting it",
                (_, None) => continue,
                _ => continue,
            };
            history.push((r.3.clone().unwrap_or_else(|| r.2.clone()), json!({ "who": if r.0 == "draft" { crate::health::SEPIA.to_string() } else { r.1.clone() }, "what": what })));
        }
        for (part, _, by, at, from) in &reviews {
            if from.is_some() || !mine.iter().any(|p| p.part == *part) {
                continue;
            }
            history.push((at.clone(), json!({ "who": by, "what": format!("approved {}", part_words(part).to_lowercase()) })));
        }
        if let Some(r) = &published {
            history.push((r.published_at.clone(), json!({ "who": r.published_by, "what": format!("published it as version {}", r.number) })));
        }
        if let Some(at) = rolled_back["at"].as_str() {
            history.push((at.to_string(), json!({ "who": rolled_back["by"], "what": format!("rolled it back, as version {}", rolled_back["number"]) })));
        }
        history.sort_by(|a, b| b.0.cmp(&a.0));
        let history: Vec<Value> = history.into_iter().map(|(at, mut entry)| {
            entry["at"] = json!(at);
            entry
        }).collect();

        // What uses what it touches, what breaks, and who sees more or less, from the parts the reader may read.
        let touches = self.what_it_touches(call, &s, &compared.parts)?;

        let approved_mine = parts.iter().filter(|p| p["change"] != "unchanged" && p["change"] != "removed" && p["review"]["state"] == "approved").count();
        let to_review = parts.iter().filter(|p| p["change"] != "unchanged" && p["change"] != "removed").count();
        let (title, _) = self.title(call, &s);
        let gaps = self.gaps_of_change(call, &s.name)?;
        let notes = s.notes.as_ref().filter(|n| everything || n.starts_with(&format!("{}: ", call.actor.id))).cloned();
        let problem = (s.kind == "fix").then(|| {
            let ty = s.failed["quarantine"].as_str();
            json!({
                "type": ty.filter(|t| self.can_read_type(call.actor, t)),
                "rows": s.failed["reasons"].as_array().map(|r| r.iter().filter_map(|x| x["rows"].as_i64()).sum::<i64>()),
                "sync_stopped": s.failed["sync_run"].is_i64(),
                // A reason or what a sync said can quote the row, so the words are for whoever is cleared for everything.
                "reasons": everything.then(|| s.failed["reasons"].clone()),
                "said": everything.then(|| s.failed["problems"].clone()),
            })
        });
        let tried = if s.trial.is_null() {
            Value::Null
        } else if s.trial["rollback"].is_i64() {
            json!({ "loaded_when_live": s.trial["rollback"] })
        } else {
            json!({
                "at": drafted_at,
                // What the trial put in quarantine and why can quote a row.
                "quarantine_total": everything.then(|| s.trial["quarantine_total"].clone()),
                "quarantine": everything.then(|| s.trial["quarantine"].clone()),
            })
        };
        let (pack, with) = crate::build::drafted(self, &s.name);
        let writes = pack.as_deref().map(|p| crate::build::writes_waiting(self, p)).unwrap_or_default();
        Ok(json!({
            "name": s.name,
            "title": title,
            "described": self.described(call, &s),
            "kind": s.kind,
            "how": how,
            // The gaps it answers, as far as the reader may see them.
            "gaps": gaps,
            "state": s.state,
            "started": { "by": s.started_by, "at": s.started_at, "with": with },
            // A pack it installs, and the writes to other systems it brings that wait for a person's review.
            "installs_pack": pack,
            "writes_to_review": writes,
            "changed_at": s.changed_at,
            "starts_from": { "number": starts_from, "version": s.starts_from },
            "rolls_back_to": s.release,
            "reason": s.reason.as_ref().filter(|_| everything || s.started_by.as_deref() == Some(call.actor.id.as_str())),
            "problem": problem,
            "added_sources": s.added_sources,
            // What joined it since: the sources, and the words as far as the reader may read them. `open` while it isn't
            // drafted, and can be left out again.
            "joined": s.joined.as_array().into_iter().flatten().map(|j| json!({
                "said": self.joined_words(call, j),
                "sources": j["sources"].as_array().into_iter().flatten().map(|s| json!({ "name": s["name"], "connector": s["connector"] })).collect::<Vec<_>>(),
                "by": j["by"],
                "at": j["at"],
                "open": j["state"] != "drafted",
            })).collect::<Vec<_>>(),
            "drafted": {
                "at": drafted_at,
                "by": drafted_by,
                "summary": everything.then(|| s.summary.clone()).filter(|t| !t.is_empty()),
                "guesses": everything.then(|| s.guesses.clone()),
                "for_everything": !everything && !s.summary.is_empty(),
                "saw_values": s.draft_saw_values,
                "values_allowed_by": s.samples_allowed_by,
            },
            "notes": notes,
            "working": working,
            "failed": failed,
            "compiles": if s.ontology.trim().is_empty() { Value::Null } else { json!(compared.compiles) },
            "tried": tried,
            "parts": parts,
            "reviewed": approved_mine,
            "to_review": to_review,
            "map": { "types": map_types, "links": map_links },
            "touches": touches,
            "published": out_published,
            "rolled_back": rolled_back,
            "roll_back": roll_back,
            "rollback_waiting": pending_rollback,
            "history": history,
            "top": levels.last(),
            "may_let_values_through": everything,
            "may_change": true,
        }))
    }
}

/// The tools this answers, as the toolkit lists and runs them (see `crate::tools::Tool`).
pub(crate) const TOOLS: &[Tool] = &[
    Tool::unlisted("changes", |e, c, a| e.changes(c, a)),
    Tool::unlisted("change", |e, c, a| e.change(c, a)),
];
