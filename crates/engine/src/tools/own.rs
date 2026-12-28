//! Sepia's own things as objects: decisions, signals, agents, sources, syncs, boards and model changes are
//! types in every model's catalog, read, listed and counted with the same tools as any other.
//!
//! Who sees one:
//! - a decision: whoever may see its run. Its reason and notes need their writer's clearance;
//! - a signal: whoever may read its record and everything its rule reads;
//! - an agent: whoever is cleared for all of it. Its measures count only the decisions the reader may see;
//! - a board: its owner and whoever it's shared with;
//! - sources, syncs and model changes: whoever may manage.
//!
//! A type the reader may not read looks the same as one that doesn't exist, and nothing hidden is counted anywhere.
//! What somebody wrote comes back untrusted, and can't be filtered, sorted or grouped by, since that would test what
//! the reader may not read.

mod loading;
mod reading;
mod types;
mod values;

pub(crate) use types::*;
use values::*;

use super::own_cel;
use super::*;
use crate::actors::Actor;
use std::collections::{BTreeMap, HashMap};

/// Who may read a type at all. Within a type, each record has its own check.
#[derive(Clone, Copy, PartialEq)]
enum Who {
    Anyone,
    People,
    Managers,
}

pub(crate) struct Prop {
    pub name: &'static str,
    pub ty: &'static str,
    pub meaning: &'static str,
    pub values: &'static [&'static str],
    pub unit: Option<&'static str>,
    /// Text a person or an agent wrote: marked untrusted, and never filtered, sorted or grouped by.
    pub written: bool,
}

const fn val(name: &'static str, ty: &'static str, meaning: &'static str) -> Prop {
    Prop { name, ty, meaning, values: &[], unit: None, written: false }
}

const fn choice(name: &'static str, values: &'static [&'static str], meaning: &'static str) -> Prop {
    Prop { name, ty: "enum", meaning, values, unit: None, written: false }
}

const fn written(name: &'static str, meaning: &'static str) -> Prop {
    Prop { name, ty: "text", meaning, values: &[], unit: None, written: true }
}

pub(crate) struct Link {
    pub name: &'static str,
    /// The type it leads to. `None` for the record a decision or a signal is about, which can be of any type.
    pub to: Option<&'static str>,
    pub many: bool,
    pub meaning: &'static str,
}

pub(crate) struct Measure {
    pub name: &'static str,
    pub returns: &'static str,
    pub unit: Option<&'static str>,
    pub meaning: &'static str,
}

pub(crate) struct OwnType {
    pub name: &'static str,
    pub meaning: &'static str,
    pub aliases: &'static [&'static str],
    pub key: &'static [&'static str],
    pub props: &'static [Prop],
    pub links: &'static [Link],
    /// Worked out for each record, like a model's record functions.
    pub measures: &'static [Measure],
    /// Worked out over a set, like a model's set functions. Every type also counts its records with `count`.
    pub metrics: &'static [Measure],
    /// What its dossier shows first.
    pub first: &'static [&'static str],
    pub questions: &'static [&'static str],
    /// Where its records are kept, which its values name as their source.
    pub table: &'static str,
    who: Who,
}

impl OwnType {
    pub fn prop(&self, name: &str) -> Option<&'static Prop> {
        self.props.iter().find(|p| p.name == name)
    }

    pub fn measure(&self, name: &str) -> Option<&'static Measure> {
        self.measures.iter().find(|m| m.name == name)
    }

    pub fn link(&self, name: &str) -> Option<&'static Link> {
        self.links.iter().find(|l| l.name == name)
    }

    /// The type of a value, property or measure, by name.
    pub fn kind_of(&self, name: &str) -> Option<&'static str> {
        self.prop(name).map(|p| p.ty).or_else(|| self.measure(name).map(|m| m.returns))
    }
}

/// What happened on a decision's record after its write was done (see `decided`).
const EFFECTS: &[&str] = &["closed", "open", "none"];

const DECISION_STATES: &[&str] = &["waiting", "scheduled", "pending", "unknown", "done", "rejected", "not_done", "declined", "withdrawn", "stopped"];

pub(crate) fn own_type(name: &str) -> Option<&'static OwnType> {
    OWN_TYPES.iter().find(|t| t.name == name)
}

/// Whether this is one of Sepia's own types, which no source fills.
pub fn is_own_type(name: &str) -> bool {
    own_type(name).is_some()
}

/// The names a model can't give its own types, because Sepia's own things already have them.
pub fn reserved_type_names() -> Vec<&'static str> {
    OWN_TYPES.iter().map(|t| t.name).collect()
}

/// The most records of one of these types a read looks at. Past it, a list says there are more.
pub(super) const MOST_OWN: usize = 2000;

/// How many runs are read from the store at a time, looking for ones the reader may see.
const PAGE: i64 = 500;

const FIRST_PER_LINK: usize = 5;

const MOST_PER_LINK: usize = 25;

const DEFAULT_LIMIT: usize = 50;

const MOST_LIMIT: usize = 200;

/// The runs that list as decisions: all but those an import made that needed nobody's approval. Each of those
/// is still a run, on the audit log with its row, but a file of a few hundred rows is one import, not that many
/// decisions. One an import made that waits for a person lists as any other.
pub(crate) const LISTED: &str = "NOT (imported IS NOT NULL AND approvals_needed = 0)";

/// Which runs a load of decisions reads.
#[derive(Clone, Copy)]
enum Runs<'x> {
    /// Every one the reader may see, up to [`MOST_OWN`].
    All,
    /// These, of those the reader may see.
    Ids(&'x [i64]),
    /// The ones these actors proposed, of those the reader may see.
    By(&'x [String]),
}

/// Whether a query only pages through a type's records, newest first, with nothing to pick or sort them by.
fn only_paged(args: &Value) -> bool {
    ["ids", "text", "via", "filter", "sort"].iter().all(|k| args.get(*k).is_none_or(Value::is_null))
}

/// A stored flag, as a signal is read from it.
struct Flag {
    id: i64,
    kind: String,
    rule: Option<String>,
    severity: String,
    message: Option<String>,
    opened: String,
    closed: Option<String>,
    title: Value,
    object: String,
    ty: String,
    raised_by: Option<String>,
    closed_by: Option<String>,
    run: Option<i64>,
}

/// One record of one of Sepia's own types, as the reader may see it.
#[derive(Clone)]
pub(crate) struct Own {
    pub id: String,
    pub title: Value,
    pub values: Map<String, Value>,
    pub links: BTreeMap<&'static str, Vec<String>>,
    pub measures: Map<String, Value>,
    /// Events, each with its id in the history part and when it happened.
    pub history: Vec<(String, String, Value)>,
    /// Runs still live on it, so a dossier can decide or settle them.
    pub runs: Vec<i64>,
    /// What a part holds beyond what every type's does, by part, such as an agent's record for each action.
    pub more: BTreeMap<&'static str, Map<String, Value>>,
}

impl Own {
    pub(super) fn new(id: impl Into<String>) -> Self {
        Own { id: id.into(), title: Value::Null, values: Map::new(), links: BTreeMap::new(), measures: Map::new(), history: Vec::new(), runs: Vec::new(), more: BTreeMap::new() }
    }

    pub(super) fn set(&mut self, name: &str, value: Value) {
        self.values.insert(name.to_string(), value);
    }
}

/// What one call has read of Sepia's own things, so a type is read once however often it's needed.
#[derive(Default)]
pub(crate) struct Owns {
    pub(crate) rows: HashMap<&'static str, (Vec<Own>, bool)>,
    clock: Option<(i64, f64)>,
}

/// Plain text of a title or value, whether or not it's marked untrusted.
fn plain(value: &Value) -> Option<String> {
    match value {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Object(o) => o.get("untrusted_text").and_then(plain),
        _ => None,
    }
}

fn is_untrusted(value: &Value) -> bool {
    value.get("untrusted_text").is_some()
}

/// A title made of words Sepia chose and a value it read, marked untrusted if that value is.
fn titled(lead: &str, value: &Value, otherwise: &str) -> Value {
    let text = match plain(value) {
        Some(t) => format!("{lead}: {t}"),
        None => format!("{lead}: {otherwise}"),
    };
    if is_untrusted(value) { untrusted(json!(text)) } else { json!(text) }
}

fn hours_between(from: &str, to: &str) -> Option<f64> {
    let (a, s) = own_cel::parse_time(from)?;
    let (b, t) = own_cel::parse_time(to)?;
    let hours = ((b - a) as f64 * 86400.0 + (t - s)) / 3600.0;
    Some((hours * 10.0).round() / 10.0)
}

/// A time as the store writes it, `2026-11-23 10:15:30.5+00`, as ISO 8601: `2026-11-23T10:15:30.5Z`.
fn iso_time(text: &str) -> String {
    match text.strip_suffix("+00") {
        Some(utc) => format!("{}Z", utc.replacen(' ', "T", 1)),
        None => text.to_string(),
    }
}

/// A type's times as ISO 8601 in UTC, the way screens and models read a time anywhere else.
fn in_iso(ty: &str, rows: &mut [Own]) {
    let Some(t) = own_type(ty) else { return };
    for own in rows {
        for (name, value) in own.values.iter_mut().chain(own.measures.iter_mut()) {
            if t.kind_of(name) == Some("timestamp")
                && let Some(text) = value.as_str()
            {
                *value = json!(iso_time(text));
            }
        }
    }
}

/// How many of these hold this value.
fn count_in(set: &[&Own], name: &str, value: &str) -> usize {
    set.iter().filter(|o| o.values.get(name).is_some_and(|v| v == value)).count()
}

/// The share of the first count in both, or nothing when both are none.
fn share(yes: usize, no: usize) -> Value {
    if yes + no == 0 { Value::Null } else { rounded(yes as f64 / (yes + no) as f64, 3) }
}

fn rounded(n: f64, places: i32) -> Value {
    let k = 10f64.powi(places);
    json!((n * k).round() / k)
}

impl<'a> Engine<'a> {
    fn may_read_own(&self, actor: &Actor, t: &OwnType) -> bool {
        match t.who {
            Who::Anyone => true,
            Who::People => actor.kind == "person",
            Who::Managers => crate::manager::may_manage(self, actor),
        }
    }

    /// One of Sepia's own types, if the actor may read it. One they can't looks the same as one that doesn't exist.
    pub(crate) fn readable_own(&self, call: &Call<'_>, name: &str) -> Result<&'static OwnType, Refusal> {
        match own_type(name) {
            Some(t) if self.may_read_own(call.actor, t) => Ok(t),
            _ => Err(Refusal::new("unknown_type", format!("There's no type `{name}` that you can read."), "Use `search_model` to find the types you can read.")),
        }
    }

    /// The time in the store now, as a day and the seconds into it, in UTC.
    fn clock(&mut self, owns: &mut Owns) -> Result<(i64, f64), Refusal> {
        if let Some(clock) = owns.clock {
            return Ok(clock);
        }
        let row = self.rows("SELECT (CURRENT_DATE - DATE '1970-01-01')::bigint, extract(epoch FROM now() - CURRENT_DATE::timestamptz)::float8", &[])?;
        let clock = (row[0].get::<_, i64>(0), row[0].get::<_, f64>(1));
        owns.clock = Some(clock);
        Ok(clock)
    }

    fn now_text(&mut self, owns: &mut Owns) -> Result<String, Refusal> {
        let (day, secs) = self.clock(owns)?;
        let s = secs as i64;
        Ok(format!("{} {:02}:{:02}:{:02}+00", own_cel::date_text(day), s / 3600, (s / 60) % 60, s % 60))
    }
}

/// Whether a value in a reply about Sepia's own things can be cited as a number or a name: a value nobody wrote can,
/// and what a person or an agent wrote can't, because it isn't something Sepia read from a record.
pub(crate) fn own_citable(ty: &str, field: &str) -> Option<Result<(), String>> {
    let t = own_type(ty)?;
    let name = field.split('.').next().unwrap_or(field);
    if t.prop(name).is_some_and(|p| p.written) {
        return Some(Err("that's something written by whoever proposed, decided or raised it, not a value read from a record".to_string()));
    }
    let known = t.kind_of(name).is_some() || t.link(name).is_some() || field.starts_with("count(");
    Some(if known { Ok(()) } else { Err(format!("`{field}` can't be read back")) })
}

/// What kind of value a name holds on one of Sepia's own types, for a citation's records behind.
pub(crate) fn own_kind(ty: &str, name: &str) -> Option<&'static str> {
    own_type(ty)?.kind_of(name)
}
