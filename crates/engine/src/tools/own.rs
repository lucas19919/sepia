//! Sepia's own things as objects. A decision, a signal, an agent, a source and its syncs, a board and
//! a change to the model are each a type built into Sepia, in every model's catalog the same way, and nobody reviews
//! or changes their definitions. Each one is read with the same `read`, in the same seven parts, listed with `query`,
//! narrowed with `spread`, found with `search`, followed with `linked` and counted with `metric`, so Decided, an
//! agent's record and data health are lists and measures over these types rather than screens of their own.
//! Investigations are among them: a type here, and a loader below that reads them through `cases`.
//!
//! Their security follows what each is about, and they're read through the same checks the rest of Sepia uses:
//! - a decision shows only to someone who may see its run, which needs its action and its record readable, and its
//!   reason and notes need their writer's clearance, the same as anywhere a run shows;
//! - a signal shows only to someone who may read its record and everything its rule reads;
//! - an agent shows only to someone cleared for all of it, and its measures count only the decisions the reader may
//!   see, so an agent's record never says more than what the reader may read of what it did;
//! - a board shows to its owner and whoever it's shared with, under the title the viewer may read;
//! - an investigation shows to its owner and whoever it's shared with, counting only what each may read of it;
//! - sources, syncs and changes to the model are for whoever may manage, as in Build today.
//!
//! A type the reader may not read looks the same as one that doesn't exist, and nothing hidden is counted anywhere: a
//! list, a count, a spread, a measure and a link all work from what the reader may already see. What a person or an
//! agent wrote, such as a reason or a note, comes back marked untrusted, and can't be used to filter, sort or group,
//! because a condition on it would test what the reader may not read.

use super::own_cel::{self, Ev, Name};
use super::*;
use crate::actors::Actor;
use std::collections::{BTreeMap, BTreeSet, HashMap};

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

/// Sepia's own types. Their names are kept for Sepia, so a model can't use them.
pub(crate) const OWN_TYPES: &[OwnType] = &[
    OwnType {
        name: "Decision",
        meaning: "A choice about a record: an action an agent or a person proposed, what a person decided and why, and what happened to its write. An action that could go ahead on its own is on the record the same way.",
        aliases: &["approval", "proposal", "decided", "choice"],
        key: &["action", "decision", "state", "proposed_by", "proposed_at"],
        props: &[
            val("action", "string", "The model's action it's about."),
            val("record_type", "string", "The type of the record it's about."),
            choice("decision", &["approved", "declined", "waiting", "withdrawn", "stopped", "not_needed"], "What a person decided: approved, declined, still waiting, withdrawn by whoever proposed it, stopped in its undo window, or not needed because it could go ahead on its own."),
            choice("state", DECISION_STATES, "What happened to its write: waiting for a person, waiting out its undo window before it goes ahead, being sent, unknown, done, refused by the other system, found not done, declined, withdrawn, or stopped in its undo window."),
            val("stopped_by", "string", "Who stopped it in its undo window, or sepia when it couldn't go ahead once its time was up."),
            val("goes_at", "timestamp", "When it goes ahead, or went ahead, at the end of its undo window."),
            val("proposed_by", "string", "Who proposed it."),
            choice("proposed_by_kind", &["person", "agent"], "Whether a person or an agent proposed it."),
            val("decided_by", "string", "The person who decided it last."),
            written("reason", "Why it was proposed, in its proposer's words."),
            written("note", "What the person who decided it last said, such as why they declined it."),
            val("approvals_needed", "integer", "How many people had to approve it."),
            val("proposed_at", "timestamp", "When it was proposed."),
            val("decided_at", "timestamp", "When a person last decided it."),
            val("finished_at", "timestamp", "When its write finished, or a decision ended it."),
            choice("effect", EFFECTS, "What happened on its record after its write was done: every signal open on the record then has closed since, some are still open, or none was open. Empty until its write is done."),
            val("replies", "integer", "How many emailed replies came back to what it sent."),
            val("answered_at", "timestamp", "When the latest emailed reply to what it sent came back."),
        ],
        links: &[
            Link { name: "record", to: None, many: false, meaning: "The record it's about." },
            Link { name: "agent", to: Some("Agent"), many: false, meaning: "The agent that proposed it, if one did." },
        ],
        measures: &[Measure { name: "hours_to_decide", returns: "decimal", unit: Some("hours"), meaning: "How long it waited for a person to decide it." }],
        metrics: &[
            Measure { name: "approval_rate", returns: "decimal", unit: None, meaning: "Of these, the share a person approved among those a person decided, from 0 to 1." },
            Measure { name: "average_hours_to_decide", returns: "decimal", unit: Some("hours"), meaning: "How long these waited for a person, on average." },
            Measure { name: "closed_rate", returns: "decimal", unit: None, meaning: "Of these whose write was done while signals were open on its record, the share whose signals have all closed since, from 0 to 1." },
        ],
        first: &["values", "links", "history"],
        questions: &["Which decisions were declined this month, and why?"],
        table: "sepia.runs",
        who: Who::Anyone,
    },
    OwnType {
        name: "Signal",
        meaning: "Something on a record to look at: a rule in the model says it needs attention, a person raised it by hand, or another system refused a write.",
        aliases: &["alert", "problem", "attention"],
        key: &["rule", "severity", "open", "opened_at"],
        props: &[
            choice("kind", &["rule", "hand", "rejected"], "What raised it: a rule in the model, a person by hand, or another system refusing a write."),
            val("rule", "string", "The model's rule that raised it, if one did."),
            choice("severity", &["high", "medium", "low"], "How serious it is."),
            val("open", "boolean", "It's still open."),
            val("record_type", "string", "The type of the record it's on."),
            written("message", "What whoever raised it said."),
            val("raised_by", "string", "Who raised it by hand, if someone did."),
            val("closed_by", "string", "Who closed it, if someone did."),
            val("opened_at", "timestamp", "When it opened."),
            val("closed_at", "timestamp", "When it closed."),
        ],
        links: &[
            Link { name: "record", to: None, many: false, meaning: "The record it's on." },
            Link { name: "decision", to: Some("Decision"), many: false, meaning: "The decision whose write another system refused, for a signal that came from one." },
        ],
        measures: &[Measure { name: "days_open", returns: "decimal", unit: Some("days"), meaning: "How long it has been open, or was until it closed." }],
        metrics: &[Measure { name: "open_count", returns: "integer", unit: None, meaning: "How many of these are still open." }],
        first: &["values", "links", "history"],
        questions: &["Which signals have been open longest?"],
        table: "sepia.flags",
        who: Who::Anyone,
    },
    OwnType {
        name: "Agent",
        meaning: "One of Sepia's agents: what it's for, its limits, and its record, as measures over the decisions it proposed.",
        aliases: &["assistant", "bot", "workforce"],
        key: &["enabled", "level", "approval_rate", "decision_count"],
        props: &[
            written("task", "What it's for, as a person wrote it."),
            val("handles", "string", "The signals it takes, as Type.rule."),
            val("enabled", "boolean", "It's working."),
            val("level", "string", "The highest level it may read."),
            val("compartments", "string", "The compartments it may read."),
            val("works_for", "string", "The person it works for, who can't approve what it proposes."),
            val("most_actions_per_day", "integer", "How many actions it may take on its own in a day."),
            val("created_at", "timestamp", "When it was made."),
            val("known_types", "string", "The types it has discovered and used lately, as far as you may read them. It starts next time with their tools."),
            val("dropped_types", "string", "The types it discovered and hasn't used for a while, as far as you may read them. It starts next time without their tools, until it needs them again."),
        ],
        links: &[Link { name: "decisions", to: Some("Decision"), many: true, meaning: "The decisions it proposed, as far as you may read them." }],
        measures: &[
            Measure { name: "decision_count", returns: "integer", unit: None, meaning: "How many of its decisions you may read." },
            Measure { name: "approved_count", returns: "integer", unit: None, meaning: "How many of those a person approved." },
            Measure { name: "declined_count", returns: "integer", unit: None, meaning: "How many of those a person declined." },
            Measure { name: "alone_count", returns: "integer", unit: None, meaning: "How many of those it could take on its own." },
            Measure { name: "approval_rate", returns: "decimal", unit: None, meaning: "Of those a person decided, the share approved, from 0 to 1." },
            Measure { name: "done_count", returns: "integer", unit: None, meaning: "How many of those had their write done." },
            Measure { name: "closed_count", returns: "integer", unit: None, meaning: "How many of those were done while signals were open on their record, and saw them all close since." },
            Measure { name: "closed_rate", returns: "decimal", unit: None, meaning: "Of those done while signals were open on their record, the share whose signals have all closed since, from 0 to 1." },
            Measure { name: "last_proposed_at", returns: "timestamp", unit: None, meaning: "When it last proposed something you may read." },
            Measure { name: "known_type_count", returns: "integer", unit: None, meaning: "How many types it starts knowing next time, of those you may read." },
            Measure { name: "tool_count", returns: "integer", unit: None, meaning: "How many tools it starts with next time, beside the one it answers with." },
        ],
        metrics: &[],
        first: &["measures", "values", "links", "history"],
        questions: &["How often were this agent's proposals approved?", "How often did its reminders get the invoice paid?"],
        table: "sepia.agents",
        who: Who::Anyone,
    },
    OwnType {
        name: "Source",
        meaning: "A system Sepia reads, such as an ERP or a CRM, with how its syncs went. Data health is measures over these and their syncs.",
        aliases: &["system", "connector", "data health"],
        key: &["connector", "healthy", "last_read_at"],
        props: &[
            val("connector", "string", "How Sepia reads it."),
            val("timezone", "string", "The time zone its times are in."),
            val("types", "string", "The types its bindings fill."),
            val("login_set", "boolean", "Its login is set in the environment Sepia is started in."),
            val("healthy", "boolean", "Its last sync read it, with nothing stopping it."),
            val("last_tried_at", "timestamp", "When a sync last tried to read it."),
            val("last_read_at", "timestamp", "When a sync last read it."),
            val("rows", "integer", "How many rows the last sync read."),
            val("problems", "integer", "How many problems stopped its last sync."),
        ],
        links: &[Link { name: "syncs", to: Some("Sync"), many: true, meaning: "The syncs that loaded what it holds." }],
        measures: &[
            Measure { name: "hours_since_read", returns: "decimal", unit: Some("hours"), meaning: "How long ago a sync last read it." },
            Measure { name: "sync_count", returns: "integer", unit: None, meaning: "How many syncs loaded what it holds." },
            Measure { name: "rows_in_quarantine", returns: "integer", unit: None, meaning: "How many of its rows wait in quarantine now." },
        ],
        metrics: &[
            Measure { name: "unhealthy_count", returns: "integer", unit: None, meaning: "How many of these didn't sync cleanly the last time." },
            Measure { name: "rows_in_quarantine_total", returns: "integer", unit: None, meaning: "How many of their rows wait in quarantine now." },
        ],
        first: &["values", "measures", "links"],
        questions: &["Which sources didn't sync cleanly?"],
        table: "sepia.source_syncs",
        who: Who::Managers,
    },
    OwnType {
        name: "Sync",
        meaning: "One load of the store from its sources, with what it found.",
        aliases: &["load", "refresh", "import"],
        key: &["started_at", "created", "changed", "quarantined"],
        props: &[
            val("started_at", "timestamp", "When it started."),
            val("model_version", "string", "The version of the model it loaded with."),
            val("seen", "integer", "How many rows it read."),
            val("created", "integer", "How many records it made."),
            val("changed", "integer", "How many records it changed."),
            val("merged", "integer", "How many records it merged into another."),
            val("missing", "integer", "How many records were gone from their source."),
            val("quarantined", "integer", "How many rows failed a check and wait in quarantine."),
        ],
        links: &[Link { name: "sources", to: Some("Source"), many: true, meaning: "The sources whose types it loaded." }],
        measures: &[Measure { name: "type_count", returns: "integer", unit: None, meaning: "How many types it loaded." }],
        metrics: &[Measure { name: "quarantined_total", returns: "integer", unit: None, meaning: "How many rows these put in quarantine." }],
        first: &["values", "links"],
        questions: &["How many rows went into quarantine this week?"],
        table: "sepia.syncs",
        who: Who::Managers,
    },
    OwnType {
        name: "Document",
        meaning: "A contract, an invoice, a letter or any other file whose text Sepia keeps: from the file store, from an email, or put on a record. It's read with `read_document` and searched with `search_documents`.",
        aliases: &["file", "contract", "attachment", "paper", "pdf"],
        key: &["format", "source", "added_at", "kind"],
        props: &[
            val("kind", "string", "What kind of document it is, one of the kinds the model names, once its name or a person says so."),
            choice("format", &["pdf", "word", "table", "slides", "text", "other"], "What sort of file it is."),
            val("source", "string", "Where it came from, such as the file store or the mailbox."),
            written("filename", "The file's name."),
            val("pages", "integer", "How many pages it has."),
            val("has_text", "boolean", "Sepia found text in it, so what it says can be searched."),
            val("level", "string", "The level it's kept at. Whoever can't read all it's filed on can't read it either."),
            val("added_at", "timestamp", "When Sepia first kept it."),
        ],
        links: &[
            Link { name: "about", to: None, many: true, meaning: "What it's filed on, such as the record it was put on, the thread it came with, or the file it's the text of." },
            Link { name: "mentions", to: None, many: true, meaning: "The records its words name, which Sepia found by a number or a name of theirs. You see the ones you may read." },
        ],
        measures: &[],
        metrics: &[Measure { name: "without_text", returns: "integer", unit: None, meaning: "How many of these have no text Sepia could read, such as scans." }],
        first: &["values", "links", "history"],
        questions: &["Which documents mention this customer?", "Which documents came in this month?"],
        table: "sepia.documents",
        who: Who::Anyone,
    },
    OwnType {
        name: "Board",
        meaning: "A board of numbers and charts, a person's own or shared with them.",
        aliases: &["dashboard"],
        key: &["owner", "charts", "shared"],
        props: &[
            val("name", "string", "What it's called, as you may read it."),
            val("owner", "string", "Whose it is."),
            val("home", "boolean", "It's your home board."),
            val("shared", "boolean", "It's someone else's, shared with you."),
            val("charts", "integer", "How many charts it holds."),
            val("about_type", "string", "The type it's about, for a board opened on one record."),
            val("created_at", "timestamp", "When it was made."),
        ],
        links: &[],
        measures: &[],
        metrics: &[],
        first: &["values"],
        questions: &[],
        table: "sepia.dashboards",
        who: Who::People,
    },
    OwnType {
        name: "ModelChange",
        meaning: "A change to the model: connecting a source, growing the model for a new goal, or fixing what stopped a sync, from its draft through review to publishing.",
        aliases: &["change request", "onboarding", "draft"],
        key: &["kind", "state", "changed_at"],
        props: &[
            val("name", "string", "Its name."),
            written("goal", "What it's for, as whoever started it wrote it."),
            choice("kind", &["new", "fix", "grow"], "Whether it starts a model, fixes one, or grows one for a new goal."),
            choice("state", &["connected", "profiled", "drafting", "drafted", "changes_requested", "published", "abandoned"], "Where it stands."),
            val("version", "string", "The version of the model it made, once it has one."),
            val("started_at", "timestamp", "When it started."),
            val("changed_at", "timestamp", "When it last changed."),
        ],
        links: &[],
        measures: &[Measure { name: "days_open", returns: "decimal", unit: Some("days"), meaning: "How long it has been going since it started." }],
        metrics: &[],
        first: &["values", "measures"],
        questions: &["Which changes to the model are waiting for review?"],
        table: "sepia.onboardings",
        who: Who::Managers,
    },
];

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

    /// Every record of a type the reader may see, newest first, and whether there were more than are read.
    pub(crate) fn own_rows(&mut self, call: &mut Call<'_>, owns: &mut Owns, ty: &'static str) -> Result<(), Refusal> {
        if owns.rows.contains_key(ty) {
            return Ok(());
        }
        let loaded = match ty {
            "Decision" => self.load_decisions(call, Runs::All)?,
            "Signal" => self.load_signals(call, owns)?,
            "Agent" => self.load_agents(call, owns)?,
            "Source" => self.load_sources(call, owns)?,
            "Sync" => self.load_syncs(call)?,
            "Board" => self.load_boards(call)?,
            "Document" => self.documents_set(call, &json!({}))?,
            "ModelChange" => self.load_changes(call, owns)?,
            _ => (Vec::new(), false),
        };
        let (mut rows, more) = loaded;
        in_iso(ty, &mut rows);
        if ty == "Decision" {
            self.add_effects(call, owns, &mut rows)?;
        }
        owns.rows.insert(ty, (rows, more));
        Ok(())
    }

    /// Some decisions, as [`Self::own_rows`] reads them all: the runs `runs` names that the reader may see, newest first,
    /// with their times in ISO 8601 and what came of each. Only these are read, so a page of a list, one dossier, or an
    /// agent's own decisions don't read every run there is.
    fn decisions_of(&mut self, call: &mut Call<'_>, owns: &mut Owns, runs: Runs<'_>) -> Result<Vec<Own>, Refusal> {
        let (mut rows, _) = self.load_decisions(call, runs)?;
        in_iso("Decision", &mut rows);
        self.add_effects(call, owns, &mut rows)?;
        Ok(rows)
    }

    /// The ids of every run the reader may see as a decision, newest first, up to [`MOST_OWN`], and whether there were
    /// more: the same runs [`Self::load_decisions`] reads, through the same check, without reading each one in full.
    fn listed_runs(&mut self, call: &Call<'_>) -> Result<(Vec<i64>, bool), Refusal> {
        let (mut out, mut before) = (Vec::new(), i64::MAX);
        loop {
            let rows = self.rows(&format!("SELECT id, object_type, object_id, action FROM sepia.runs WHERE id < $1 AND {LISTED} ORDER BY id DESC LIMIT {PAGE}"), &[&before])?;
            let keys: Vec<(String, Option<String>, String)> = rows.iter().map(|r| (r.get(1), r.get(2), r.get(3))).collect();
            let shown = self.runs_visible(call, &keys)?;
            for (row, shown) in rows.iter().zip(shown) {
                before = row.get(0);
                if !shown {
                    continue;
                }
                if out.len() == MOST_OWN {
                    return Ok((out, true));
                }
                out.push(row.get(0));
            }
            if (rows.len() as i64) < PAGE {
                return Ok((out, false));
            }
        }
    }

    /// What happened on each done decision's record after its write, from the signals the reader may see, the same as
    /// Decided says it.
    fn add_effects(&mut self, call: &mut Call<'_>, owns: &mut Owns, rows: &mut [Own]) -> Result<(), Refusal> {
        let done = |o: &Own| o.values.get("state") == Some(&json!("done"));
        if !rows.iter().any(done) {
            return Ok(());
        }
        self.own_rows(call, owns, "Signal")?;
        let by_record = super::decided::by_record(Self::rows_of(owns, "Signal"));
        for own in rows.iter_mut().filter(|o| done(o)) {
            let ty = own.values.get("record_type").and_then(Value::as_str).unwrap_or_default().to_string();
            let object = own.links.get("record").and_then(|r| r.first()).cloned();
            let Some(finished) = own.values.get("finished_at").and_then(Value::as_str).and_then(super::decided::seconds) else { continue };
            let effect = self.effect(&ty, object.as_deref(), finished, &by_record);
            let said = match (effect["signals"].as_array().is_some_and(|s| !s.is_empty()), effect["known"] == true) {
                (false, _) => "none",
                (true, true) => "closed",
                (true, false) => "open",
            };
            own.set("effect", json!(said));
        }
        Ok(())
    }

    fn rows_of<'o>(owns: &'o Owns, ty: &str) -> &'o [Own] {
        owns.rows.get(ty).map(|(rows, _)| rows.as_slice()).unwrap_or(&[])
    }

    /// The agents the reader is cleared for all of. A person and an agent at the same clearance see the same ones. An
    /// agent also sees itself, as it is now: at what it may read in this session, which its model's limit can hold below
    /// its own clearance, so its record says only what it may read.
    fn visible_agents(&mut self, call: &Call<'_>) -> Result<BTreeMap<String, Actor>, Refusal> {
        let ids: Vec<String> = self.rows("SELECT a.id FROM sepia.agents a JOIN sepia.actors x ON x.id = a.id WHERE x.disabled_at IS NULL ORDER BY a.id", &[])?.iter().map(|r| r.get(0)).collect();
        let mut out = BTreeMap::new();
        for id in ids {
            if call.actor.kind == "agent" && call.actor.id == id {
                out.insert(id, call.actor.clone());
                continue;
            }
            let Ok(agent) = crate::actors::current(&mut self.client, &self.compiled.ontology, &id) else { continue };
            if call.actor.clearance.covers(&agent.clearance) {
                out.insert(id, agent);
            }
        }
        Ok(out)
    }

    /// Decisions: the runs the reader may see, through the same check as everywhere a run shows, so one about a record
    /// they can't read leaves no trace. `runs` says which: every one, some by id, or the ones some actors proposed.
    fn load_decisions(&mut self, call: &mut Call<'_>, runs: Runs<'_>) -> Result<(Vec<Own>, bool), Refusal> {
        let agents = self.visible_agents(call)?;
        let (ids, by): (Option<Vec<i64>>, Option<Vec<String>>) = match runs {
            Runs::All => (None, None),
            Runs::Ids(ids) => (Some(ids.to_vec()), None),
            Runs::By(by) => (None, Some(by.to_vec())),
        };
        let (mut seen, mut more, mut before) = (Vec::new(), false, i64::MAX);
        'pages: loop {
            let rows = self.rows(
                &format!(
                    "SELECT {} FROM sepia.runs WHERE id < $1 AND {LISTED} AND ($2::bigint[] IS NULL OR id = ANY($2)) AND ($3::text[] IS NULL OR actor_id = ANY($3)) ORDER BY id DESC LIMIT {PAGE}",
                    crate::acting::VIEW
                ),
                &[&before, &ids, &by],
            )?;
            let keys: Vec<(String, Option<String>, String)> = rows.iter().map(|r| (r.get(1), r.get(2), r.get(3))).collect();
            let shown = self.runs_visible(call, &keys)?;
            for (row, shown) in rows.iter().zip(shown) {
                before = row.get(0);
                if !shown {
                    continue;
                }
                if seen.len() == MOST_OWN {
                    more = true;
                    break 'pages;
                }
                let ty: String = row.get(1);
                let needed: i32 = row.get(11);
                let view = self.view_of(call, row)?;
                seen.push((view, ty, needed));
            }
            if (rows.len() as i64) < PAGE {
                break;
            }
        }
        let ids: Vec<i64> = seen.iter().filter_map(|(v, _, _)| v["run"].as_i64()).collect();
        // Replies to what each sent, which are read at the decision's level, so only for these.
        let asked: Vec<(i64, String, String)> = seen.iter().filter_map(|(v, ty, _)| Some((v["run"].as_i64()?, ty.clone(), v["action"].as_str()?.to_string()))).collect();
        let mut replies: HashMap<i64, Vec<super::replies::Reply>> = HashMap::new();
        for reply in self.replies_to(call, &asked)? {
            replies.entry(reply.run).or_default().push(reply);
        }
        let mut decided: HashMap<i64, Vec<String>> = HashMap::new();
        for r in self.rows("SELECT run_id, at::text FROM sepia.approvals WHERE run_id = ANY($1) ORDER BY at", &[&ids])? {
            decided.entry(r.get(0)).or_default().push(r.get(1));
        }
        let mut out = Vec::new();
        for (view, ty, needed) in seen {
            let run = view["run"].as_i64().unwrap_or_default();
            let mut own = Own::new(run.to_string());
            let action = view["action"].as_str().unwrap_or_default().to_string();
            let state = view["state"].as_str().unwrap_or_default().to_string();
            let decisions = view["decisions"].as_array().cloned().unwrap_or_default();
            let times = decided.remove(&run).unwrap_or_default();
            let decision = if decisions.iter().any(|d| d["decision"] == "declined") || state == "declined" {
                "declined"
            } else if state == "withdrawn" {
                "withdrawn"
            } else if state == "stopped" {
                "stopped"
            } else if state == "waiting" {
                "waiting"
            } else if needed == 0 {
                "not_needed"
            } else {
                "approved"
            };
            let last = decisions.last();
            own.set("action", json!(action));
            own.set("record_type", json!(ty));
            own.set("decision", json!(decision));
            own.set("state", json!(state));
            own.set("proposed_by", view["proposed_by"].clone());
            own.set("proposed_by_kind", view.get("proposed_by_kind").cloned().unwrap_or(Value::Null));
            own.set("decided_by", last.map(|d| d["person"].clone()).unwrap_or(Value::Null));
            own.set("reason", view["reason"].clone());
            own.set("note", last.map(|d| d["note"].clone()).unwrap_or(Value::Null));
            own.set("approvals_needed", json!(needed));
            own.set("stopped_by", view.get("stopped_by").cloned().unwrap_or(Value::Null));
            own.set("goes_at", view.get("goes_at").or(view.get("waited_until")).cloned().unwrap_or(Value::Null));
            own.set("proposed_at", view["created_at"].clone());
            own.set("decided_at", times.last().map(|t| json!(t)).unwrap_or(Value::Null));
            own.set("finished_at", view.get("finished_at").cloned().unwrap_or(Value::Null));
            let hours = match (view["created_at"].as_str(), times.last()) {
                (Some(from), Some(to)) => hours_between(from, to).map(|h| json!(h)).unwrap_or(Value::Null),
                _ => Value::Null,
            };
            own.measures.insert("hours_to_decide".into(), hours);
            let about = view.get("title").cloned().unwrap_or(Value::Null);
            let fallback = view["object"].as_str().map(str::to_string).unwrap_or_else(|| format!("a new {ty}"));
            own.title = titled(&action, &about, &fallback);
            if let Some(object) = view["object"].as_str() {
                own.links.insert("record", vec![object.to_string()]);
            }
            let by = view["proposed_by"].as_str().unwrap_or_default();
            if view.get("proposed_by_kind") == Some(&json!("agent")) && agents.contains_key(by) {
                own.links.insert("agent", vec![format!("Agent/{by}")]);
            }
            // What happened to it, in order: proposed, each decision, and how it ended.
            let created = view["created_at"].as_str().unwrap_or_default().to_string();
            own.history.push(("proposed".into(), created.clone(), json!({ "at": created, "kind": "proposed", "by": view["proposed_by"], "by_kind": own.values["proposed_by_kind"], "reason": view["reason"], "action": action, "state": state })));
            for (n, (d, at)) in decisions.iter().zip(&times).enumerate() {
                own.history.push((format!("decided.{}", n + 1), at.clone(), json!({ "at": at, "kind": "decided", "by": d["person"], "decision": d["decision"], "note": d["note"], "action": action })));
            }
            if let Some(finished) = view.get("finished_at").and_then(Value::as_str) {
                let mut event = json!({ "at": finished, "kind": "finished", "state": state, "action": action });
                for key in ["result", "message", "settled_by", "stopped_by"] {
                    if let Some(value) = view.get(key) {
                        event[key] = value.clone();
                    }
                }
                own.history.push(("finished".into(), finished.to_string(), event));
            }
            let answers = replies.remove(&run).unwrap_or_default();
            own.set("replies", json!(answers.len()));
            own.set("answered_at", answers.last().map(|r| json!(r.at)).unwrap_or(Value::Null));
            for reply in answers {
                let id = format!("reply{}", reply.value["reply"]);
                let mut event = reply.value;
                event["action"] = json!(action);
                own.history.push((id, reply.at, event));
            }
            if ["waiting", "scheduled", "pending", "unknown"].contains(&state.as_str()) {
                own.runs.push(run);
            }
            out.push(own);
        }
        Ok((out, more))
    }

    /// The titles of some records of one model type, as the reader may read them.
    fn model_titles(&mut self, call: &mut Call<'_>, ty: &str, ids: &[String]) -> Result<HashMap<String, Value>, Refusal> {
        let Some(t) = self.object_type(ty) else { return Ok(HashMap::new()) };
        let column = self.column(call, ty, "r", "title", &t.title, true)?;
        let select = Self::select_list(std::slice::from_ref(&column));
        let level = call.actor.clearance.level as i32;
        let columns = if select.is_empty() { String::new() } else { format!(", {}", select.join(", ")) };
        let mut out = HashMap::new();
        for row in self.rows(&format!("SELECT r._id{columns} FROM {} r WHERE r._id = ANY($1) AND r._level <= $2", table(ty)), &[&ids, &level])? {
            let id: String = row.get(0);
            let object = format!("{ty}/{id}");
            let mut values = Self::read_columns(call, &object, std::slice::from_ref(&column), &row, 1)?;
            out.insert(id, values.remove("title").unwrap_or(Value::Null));
        }
        Ok(out)
    }

    /// Signals: the flags the reader may see, through the same conditions as `flags` and a record's signals, so one on a
    /// record they can't read, or whose rule reads what they can't, isn't there.
    fn load_signals(&mut self, call: &mut Call<'_>, owns: &mut Owns) -> Result<(Vec<Own>, bool), Refusal> {
        let level = call.actor.clearance.level as i32;
        let held: Vec<String> = call.actor.clearance.compartments.iter().cloned().collect();
        let types: Vec<String> = self.compiled.ontology.object_types.keys().filter(|ty| self.can_read_type(call.actor, ty)).cloned().collect();
        let mut found: Vec<Flag> = Vec::new();
        let mut more = false;
        for ty in types {
            let (readable, hidden) = self.rule_reach(call, &ty)?;
            let rows = self.rows(
                &format!(
                    "SELECT f.id, f.kind, f.rule, f.severity, f.message, f.opened_at::text, f.closed_at::text, r._id, f.raised_by, f.closed_by, f.run_id
                     FROM sepia.flags f
                     LEFT JOIN sepia.merges m ON m.object_type = f.object_type AND m.from_id = f.object_id
                     JOIN {target} r ON r._id = COALESCE(m.into_id, f.object_id)
                     WHERE f.object_type = $1 AND r._level <= $2 AND f.level <= $2 AND f.compartments <@ $3
                       AND (f.kind <> 'rule' OR f.rule = ANY($4)){hidden}
                     ORDER BY f.id DESC LIMIT {}",
                    MOST_OWN + 1,
                    target = table(&ty),
                ),
                &[&ty, &level, &held, &readable],
            )?;
            more |= rows.len() > MOST_OWN;
            let ids: Vec<String> = rows.iter().map(|r| r.get(7)).collect();
            let titles = self.model_titles(call, &ty, &ids)?;
            for r in rows.iter().take(MOST_OWN) {
                let record: String = r.get(7);
                found.push(Flag {
                    id: r.get(0),
                    kind: r.get(1),
                    rule: r.get(2),
                    severity: r.get(3),
                    message: r.get(4),
                    opened: r.get(5),
                    closed: r.get(6),
                    title: titles.get(&record).cloned().unwrap_or(Value::Null),
                    object: format!("{ty}/{record}"),
                    ty: ty.clone(),
                    raised_by: r.get(8),
                    closed_by: r.get(9),
                    run: r.get(10),
                });
            }
        }
        found.sort_by_key(|f| std::cmp::Reverse(f.id));
        if found.len() > MOST_OWN {
            found.truncate(MOST_OWN);
            more = true;
        }
        // A signal from a refused write links to its decision, if the reader may see that run.
        let runs: Vec<i64> = found.iter().filter_map(|f| f.run).collect();
        let mut visible_runs = BTreeSet::new();
        for r in self.rows("SELECT id, object_type, object_id, action FROM sepia.runs WHERE id = ANY($1)", &[&runs])? {
            let (id, ty, object, action): (i64, String, Option<String>, String) = (r.get(0), r.get(1), r.get(2), r.get(3));
            if self.run_visible(call, &ty, object.as_deref(), &action)? {
                visible_runs.insert(id);
            }
        }
        let now = self.now_text(owns)?;
        let mut out = Vec::new();
        for f in found {
            let Flag { id, kind, rule, severity, message, opened, closed, title, object, ty, raised_by, closed_by, run } = f;
            let mut own = Own::new(id.to_string());
            call.records.push(object.clone());
            own.set("kind", json!(kind));
            own.set("rule", json!(rule));
            own.set("severity", json!(severity));
            own.set("open", json!(closed.is_none()));
            own.set("record_type", json!(ty));
            own.set("message", message.map(|m| untrusted(json!(m))).unwrap_or(Value::Null));
            own.set("raised_by", json!(raised_by));
            own.set("closed_by", json!(closed_by));
            own.set("opened_at", json!(opened));
            own.set("closed_at", json!(closed));
            own.measures.insert("days_open".into(), hours_between(&opened, closed.as_deref().unwrap_or(&now)).map(|h| rounded(h / 24.0, 1)).unwrap_or(Value::Null));
            let lead = match (kind.as_str(), &rule) {
                (_, Some(rule)) => rule.clone(),
                ("hand", _) => "raised_by_hand".to_string(),
                _ => "write_refused".to_string(),
            };
            own.title = titled(&lead, &title, &object);
            own.links.insert("record", vec![object.clone()]);
            if let Some(run) = run.filter(|r| visible_runs.contains(r)) {
                own.links.insert("decision", vec![format!("Decision/{run}")]);
            }
            let meaning = rule.as_deref().and_then(|r| self.object_type(&ty).and_then(|t| t.rules.get(r))).map(|r| r.meaning.clone());
            own.history.push(("opened".into(), opened.clone(), json!({ "at": opened, "kind": "signal_opened", "signal": { "kind": kind, "rule": rule, "severity": severity, "meaning": meaning } })));
            if let Some(closed) = closed {
                own.history.push(("closed".into(), closed.clone(), json!({ "at": closed, "kind": "signal_closed", "by": own.values["closed_by"], "signal": { "kind": kind, "rule": rule, "severity": severity } })));
            }
            out.push(own);
        }
        Ok((out, more))
    }

    /// Agents: those the reader is cleared for all of, with their record as measures over the decisions the reader may
    /// see. So an agent's record says nothing about what it did on records the reader can't read.
    fn load_agents(&mut self, call: &mut Call<'_>, owns: &mut Owns) -> Result<(Vec<Own>, bool), Refusal> {
        let agents = self.visible_agents(call)?;
        // Only the decisions these agents proposed are read, and none at all when the reader sees no agent.
        let proposers: Vec<String> = agents.keys().cloned().collect();
        let decisions = if proposers.is_empty() { Vec::new() } else { self.decisions_of(call, owns, Runs::By(&proposers))? };
        let rows = self.rows(
            "SELECT a.id, a.task, a.handles, a.enabled, a.most_runs_per_day, x.created_at::text FROM sepia.agents a JOIN sepia.actors x ON x.id = a.id WHERE x.disabled_at IS NULL ORDER BY a.id",
            &[],
        )?;
        let compiled = self.compiled;
        let levels = &compiled.ontology.levels;
        let mut out = Vec::new();
        for row in &rows {
            let id: String = row.get(0);
            let Some(agent) = agents.get(&id) else { continue };
            let mut own = Own::new(id.clone());
            own.title = json!(id);
            own.set("task", untrusted(json!(row.get::<_, String>(1))));
            // A signal it takes is named only if the reader may read its type, which matters when it reads itself.
            let handles: Vec<String> = row.get::<_, Vec<String>>(2).into_iter().filter(|h| h.split_once('.').is_some_and(|(ty, _)| self.can_read_type(call.actor, ty))).collect();
            own.set("handles", json!(handles.join(", ")));
            own.set("enabled", json!(row.get::<_, bool>(3)));
            own.set("level", json!(levels.get(agent.clearance.level)));
            own.set("compartments", json!(agent.clearance.compartments.iter().cloned().collect::<Vec<_>>().join(", ")));
            own.set("works_for", json!(agent.works_for));
            own.set("most_actions_per_day", json!(row.get::<_, Option<i32>>(4)));
            own.set("created_at", json!(row.get::<_, String>(5)));
            let mine: Vec<&Own> = decisions.iter().filter(|d| d.values["proposed_by"] == id.as_str()).collect();
            let count = |what: &str| mine.iter().filter(|d| d.values["decision"] == what).count();
            let (approved, declined, alone) = (count("approved"), count("declined"), count("not_needed"));
            own.measures.insert("decision_count".into(), json!(mine.len()));
            own.measures.insert("approved_count".into(), json!(approved));
            own.measures.insert("declined_count".into(), json!(declined));
            own.measures.insert("alone_count".into(), json!(alone));
            own.measures.insert("approval_rate".into(), if approved + declined > 0 { rounded(approved as f64 / (approved + declined) as f64, 3) } else { Value::Null });
            own.measures.insert("last_proposed_at".into(), mine.first().map(|d| d.values["proposed_at"].clone()).unwrap_or(Value::Null));
            let (done, closed, open) = (count_in(&mine, "state", "done"), count_in(&mine, "effect", "closed"), count_in(&mine, "effect", "open"));
            own.measures.insert("done_count".into(), json!(done));
            own.measures.insert("closed_count".into(), json!(closed));
            own.measures.insert("closed_rate".into(), share(closed, open));
            // Its record for each action it proposed, so it can say how one kind of proposal went.
            let mut actions: BTreeMap<String, Vec<&Own>> = BTreeMap::new();
            for d in &mine {
                let action = format!("{}.{}", d.values["record_type"].as_str().unwrap_or_default(), d.values["action"].as_str().unwrap_or_default());
                actions.entry(action).or_default().push(d);
            }
            let by_action: Vec<Value> = actions
                .iter()
                .map(|(action, ds)| {
                    let (approved, declined) = (count_in(ds, "decision", "approved"), count_in(ds, "decision", "declined"));
                    let (closed, open) = (count_in(ds, "effect", "closed"), count_in(ds, "effect", "open"));
                    let meaning = action.split_once('.').and_then(|(ty, a)| self.object_type(ty)?.actions.get(a)).map(|a| json!(a.meaning)).unwrap_or(Value::Null);
                    json!({
                        "part": format!("Agent/{id}#measures.by_action.{action}"),
                        "action": action,
                        "meaning": meaning,
                        "decision_count": ds.len(),
                        "approved_count": approved,
                        "declined_count": declined,
                        "alone_count": count_in(ds, "decision", "not_needed"),
                        "approval_rate": share(approved, declined),
                        "done_count": count_in(ds, "state", "done"),
                        "closed_count": closed,
                        "closed_rate": share(closed, open),
                    })
                })
                .collect();
            own.more.entry("measures").or_default().insert("by_action".into(), json!(by_action));
            own.links.insert("decisions", mine.iter().map(|d| format!("Decision/{}", d.id)).collect());
            for d in mine.iter().take(50) {
                let at = d.values["proposed_at"].as_str().unwrap_or_default().to_string();
                own.history.push((format!("d{}", d.id), at.clone(), json!({ "at": at, "kind": "proposed", "by": id, "by_kind": "agent", "decision": format!("Decision/{}", d.id), "action": d.values["action"], "state": d.values["state"], "outcome": d.values["decision"], "about": d.links.get("record").and_then(|r| r.first()) })));
            }
            self.add_known_world(call, &mut own, agent);
            out.push(own);
        }
        Ok((out, false))
    }

    /// An agent's known world, read at what the agent may read now and at what the reader may read: the types it starts
    /// its next run knowing, the tools those give it, and the types that dropped out, each discovery on its timeline.
    fn add_known_world(&mut self, call: &Call<'_>, own: &mut Own, agent: &Actor) {
        let world: Vec<crate::known::Known> = crate::known::world(self, &agent.id, agent).into_iter().filter(|k| self.can_read_type(call.actor, &k.ty)).collect();
        let (kept, dropped): (Vec<&crate::known::Known>, Vec<&crate::known::Known>) = world.iter().partition(|k| !k.dropped);
        let names = |ks: &[&crate::known::Known]| if ks.is_empty() { Value::Null } else { json!(ks.iter().map(|k| k.ty.as_str()).collect::<Vec<_>>().join(", ")) };
        own.set("known_types", names(&kept));
        own.set("dropped_types", names(&dropped));
        let starting: Vec<String> = kept.iter().map(|k| k.ty.clone()).collect();
        own.measures.insert("known_type_count".into(), json!(starting.len()));
        own.measures.insert("tool_count".into(), json!(crate::toolset::listed(self, agent, &starting, crate::toolset::Surface::Agent).len()));
        for k in &world {
            let at = iso_time(&k.discovered_at);
            let tools = crate::toolset::type_tool_names(self, agent, &k.ty, crate::toolset::Surface::Agent);
            own.history.push((
                format!("known.{}", k.ty),
                at.clone(),
                json!({ "at": at, "kind": "discovered", "by": agent.id, "type": k.ty, "tools": tools, "last_used_at": iso_time(&k.last_used_at), "uses": k.uses, "runs_since": k.runs_since, "dropped": k.dropped }),
            ));
        }
    }

    /// The types each source's bindings fill.
    fn source_types(&self) -> BTreeMap<String, BTreeSet<String>> {
        let mut out: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        if let Some(bindings) = self.compiled.bindings.as_ref() {
            for name in bindings.sources.keys() {
                out.entry(name.clone()).or_default();
            }
            for b in &bindings.bindings {
                for source in b.read_sources() {
                    out.entry(source).or_default().insert(b.object_type.clone());
                }
            }
        }
        out
    }

    /// Sources: each system the live model reads, with its own last sync. Only whether its login is set, never what it is.
    fn load_sources(&mut self, call: &mut Call<'_>, owns: &mut Owns) -> Result<(Vec<Own>, bool), Refusal> {
        self.own_rows(call, owns, "Sync")?;
        let now = self.now_text(owns)?;
        let types = self.source_types();
        let syncs = Self::rows_of(owns, "Sync");
        let mut last: HashMap<String, (String, Option<String>, Option<i64>, i64)> = HashMap::new();
        for r in self.rows("SELECT source, last_tried::text, last_read::text, rows, COALESCE(jsonb_array_length(CASE WHEN jsonb_typeof(problems) = 'array' THEN problems END), CASE WHEN problems IS NULL OR problems = 'null'::jsonb THEN 0 ELSE 1 END) FROM sepia.source_syncs", &[])? {
            last.insert(r.get(0), (r.get(1), r.get(2), r.get(3), r.get::<_, i32>(4) as i64));
        }
        // A record's id starts with the source it came from, so a waiting row says which source it's from.
        let mut waiting: HashMap<String, i64> = HashMap::new();
        for r in self.rows("SELECT split_part(object_id, ':', 1), count(*) FROM sepia.quarantine WHERE resolved_sync IS NULL GROUP BY 1", &[])? {
            waiting.insert(r.get(0), r.get(1));
        }
        let mut out = Vec::new();
        let declared: Vec<(String, String, Option<String>)> =
            self.compiled.bindings.iter().flat_map(|b| &b.sources).map(|(name, s)| (name.clone(), s.connector.clone(), s.timezone.clone())).collect();
        for (name, connector, timezone) in declared {
            let mut own = Own::new(name.clone());
            own.title = json!(name);
            let filled = types.get(&name).cloned().unwrap_or_default();
            own.set("connector", json!(connector));
            own.set("timezone", json!(timezone));
            own.set("types", json!(filled.iter().cloned().collect::<Vec<_>>().join(", ")));
            own.set("login_set", json!(std::env::var_os(format!("SEPIA_SOURCE_{}_DSN", name.to_uppercase())).is_some()));
            let (tried, read, rows, problems) = last.get(&name).cloned().map(|(t, r, n, p)| (Some(t), r, n, p)).unwrap_or((None, None, None, 0));
            own.set("healthy", json!(read.is_some() && read == tried && problems == 0));
            own.set("last_tried_at", json!(tried));
            own.set("last_read_at", json!(read));
            own.set("rows", json!(rows));
            own.set("problems", json!(problems));
            own.measures.insert("hours_since_read".into(), read.as_deref().and_then(|r| hours_between(r, &now)).map(|h| json!(h)).unwrap_or(Value::Null));
            let loaded: Vec<String> = syncs.iter().filter(|s| s.links.get("sources").is_some_and(|l| l.contains(&format!("Source/{name}")))).map(|s| format!("Sync/{}", s.id)).collect();
            own.measures.insert("sync_count".into(), json!(loaded.len()));
            own.measures.insert("rows_in_quarantine".into(), json!(waiting.get(&name).copied().unwrap_or(0)));
            own.links.insert("syncs", loaded);
            out.push(own);
        }
        Ok((out, false))
    }

    /// Syncs: each load of the store, with what it found, summed over the types it loaded.
    fn load_syncs(&mut self, _call: &mut Call<'_>) -> Result<(Vec<Own>, bool), Refusal> {
        let types = self.source_types();
        let rows = self.rows(&format!("SELECT id, version, started_at::text, stats FROM sepia.syncs ORDER BY id DESC LIMIT {}", MOST_OWN + 1), &[])?;
        let more = rows.len() > MOST_OWN;
        let mut out = Vec::new();
        for row in rows.iter().take(MOST_OWN) {
            let id: i64 = row.get(0);
            let mut own = Own::new(id.to_string());
            let started: String = row.get(2);
            own.title = json!(format!("Sync {id}: {}", started.get(..16).unwrap_or(&started)));
            own.set("started_at", json!(started));
            own.set("model_version", json!(row.get::<_, String>(1)));
            let stats: Value = row.get::<_, Option<Value>>(3).unwrap_or(Value::Null);
            let by_type = stats["types"].as_object().cloned().unwrap_or_default();
            for key in ["seen", "created", "changed", "merged", "missing", "quarantined"] {
                let sum: i64 = by_type.values().filter_map(|t| t[key].as_i64()).sum();
                own.set(key, if by_type.is_empty() { Value::Null } else { json!(sum) });
            }
            own.measures.insert("type_count".into(), json!(by_type.len()));
            let sources: Vec<String> = types.iter().filter(|(_, filled)| filled.iter().any(|t| by_type.contains_key(t))).map(|(s, _)| format!("Source/{s}")).collect();
            own.links.insert("sources", sources);
            own.history.push(("started".into(), started.clone(), json!({ "at": started, "kind": "sync_started" })));
            out.push(own);
        }
        Ok((out, more))
    }

    /// Boards: the person's own and those shared with them, by themselves or through a team, under the title they may
    /// read. Reading them makes nothing, not even a home board.
    fn load_boards(&mut self, call: &mut Call<'_>) -> Result<(Vec<Own>, bool), Refusal> {
        let me = call.actor.id.clone();
        let rows = self.rows(
            &format!(
                "SELECT d.id, d.title, d.is_home, d.owner, d.about_type, d.writer_level, d.writer_compartments,
                        (SELECT count(*) FROM sepia.widgets w WHERE w.dashboard_id = d.id), d.created_at::text
                 FROM sepia.dashboards d
                 WHERE d.owner = $1 OR {}
                 ORDER BY d.id",
                crate::dashboards::shared_with(1)
            ),
            &[&me],
        )?;
        let mut out = Vec::new();
        for r in &rows {
            let id: i64 = r.get(0);
            let owner: String = r.get(3);
            let (level, compartments) = crate::dashboards::stamp(&mut self.client, &self.compiled.ontology.levels, &owner, r.get(5), r.get(6));
            let name = crate::dashboards::board_title(call.actor, &owner, level, &compartments, r.get::<_, String>(1));
            let mut own = Own::new(id.to_string());
            own.title = json!(name);
            own.set("name", json!(name));
            own.set("owner", json!(owner));
            own.set("home", json!(r.get::<_, bool>(2) && owner == me));
            own.set("shared", json!(owner != me));
            own.set("charts", json!(r.get::<_, i64>(7)));
            own.set("about_type", json!(r.get::<_, Option<String>>(4).filter(|ty| self.can_read_type(call.actor, ty))));
            own.set("created_at", json!(r.get::<_, String>(8)));
            out.push(own);
        }
        Ok((out, false))
    }

    /// Changes to the model, newest first. Their goals can hold anything a source does, so they're marked untrusted.
    fn load_changes(&mut self, _call: &mut Call<'_>, owns: &mut Owns) -> Result<(Vec<Own>, bool), Refusal> {
        let now = self.now_text(owns)?;
        let rows = self.rows(
            &format!(
                "SELECT name, goal, COALESCE(seed->>'kind', 'new'), state, version, started_at::text, changed_at::text FROM sepia.onboardings ORDER BY changed_at DESC, name LIMIT {}",
                MOST_OWN + 1
            ),
            &[],
        )?;
        let more = rows.len() > MOST_OWN;
        let mut out = Vec::new();
        for r in rows.iter().take(MOST_OWN) {
            let name: String = r.get(0);
            let mut own = Own::new(name.clone());
            let goal = untrusted(json!(r.get::<_, String>(1)));
            own.title = goal.clone();
            own.set("name", json!(name));
            own.set("goal", goal);
            own.set("kind", json!(r.get::<_, String>(2)));
            own.set("state", json!(r.get::<_, String>(3)));
            own.set("version", json!(r.get::<_, Option<String>>(4)));
            let (started, changed): (String, String) = (r.get(5), r.get(6));
            own.set("started_at", json!(started));
            own.set("changed_at", json!(changed));
            own.measures.insert("days_open".into(), hours_between(&started, &now).map(|h| rounded(h / 24.0, 1)).unwrap_or(Value::Null));
            own.history.push(("started".into(), started.clone(), json!({ "at": started, "kind": "started" })));
            if changed != started {
                own.history.push(("changed".into(), changed.clone(), json!({ "at": changed, "kind": "changed", "state": r.get::<_, String>(3) })));
            }
            out.push(own);
        }
        Ok((out, more))
    }

    /// One record by its id, if the reader may see it. One they can't looks the same as one that isn't there.
    fn own_one(&mut self, call: &mut Call<'_>, owns: &mut Owns, t: &'static OwnType, id: &str) -> Result<Own, Refusal> {
        // One decision is read alone, unless this call has read them all already.
        if t.name == "Decision" && !owns.rows.contains_key("Decision") {
            let run: i64 = id.parse().map_err(|_| Refusal::not_found())?;
            return self.decisions_of(call, owns, Runs::Ids(&[run]))?.pop().ok_or_else(Refusal::not_found);
        }
        if t.name == "Document" {
            let mut found = [self.one_document(call, id)?];
            in_iso(t.name, &mut found);
            let [found] = found;
            return Ok(found);
        }
        self.own_rows(call, owns, t.name)?;
        Self::rows_of(owns, t.name).iter().find(|o| o.id == id).cloned().ok_or_else(Refusal::not_found)
    }

    /// The title of any record, of a model's type or one of Sepia's own, as the reader may read it.
    fn any_title(&mut self, call: &mut Call<'_>, owns: &mut Owns, object: &str) -> Result<Option<Value>, Refusal> {
        let Some((ty, id)) = object.split_once('/') else { return Ok(None) };
        if let Some(t) = own_type(ty) {
            if !self.may_read_own(call.actor, t) {
                return Ok(None);
            }
            return Ok(self.own_one(call, owns, t, id).ok().map(|o| o.title));
        }
        match self.visible(call, object) {
            Ok((ty, id)) => {
                let ty = ty.to_string();
                Ok(Some(self.title_of(call, &ty, &id)?))
            }
            Err(_) => Ok(None),
        }
    }

    /// A tool call about one of Sepia's own types, if it is one. Everything else goes on to the model's tools.
    pub(crate) fn own_tool(&mut self, call: &mut Call<'_>, tool: &str, args: &Value) -> Option<Result<Value, Refusal>> {
        let named = |key: &str| optional_string(args, key).map(|s| s.split(['/', '.']).next().unwrap_or(s).to_string());
        let ty = match tool {
            "read" | "open" | "linked" | "compute" | "history" | "neighbourhood" | "prepare_action" | "run_action" | "flag" => named("object"),
            "query" | "spread" | "search" | "flags" | "agent_candidates" => named("type"),
            "metric" => named("name"),
            "path" => named("from"),
            _ => None,
        }?;
        let t = own_type(&ty)?;
        let mut owns = Owns::default();
        Some(self.readable_own(call, t.name).and_then(|t| match tool {
            // Sepia's own things aren't kept in the history, so they can only be read as they are now.
            "read" if args.get("as_of").is_some_and(|a| !a.is_null()) => Err(Refusal::new(
                "no_past",
                format!("A {} is one of Sepia's own things, which can only be read as it is now.", t.name),
                "Leave `as_of` out.",
            )),
            "read" | "open" => self.own_read(call, &mut owns, t, args),
            "query" => self.own_query(call, &mut owns, t, args),
            "metric" => self.own_metric(call, &mut owns, t, args),
            "spread" => self.own_spread(call, &mut owns, t, args),
            "search" => self.own_search(call, &mut owns, t, args),
            "linked" => self.own_linked(call, &mut owns, t, args),
            "compute" => self.own_compute(call, &mut owns, t, args),
            "neighbourhood" if t.name == "Document" => self.document_around(call, &mut owns, t, args),
            "prepare_action" | "run_action" | "flag" => Err(Refusal::new(
                "sepias_own",
                format!("A {} is one of Sepia's own things, so it has no actions in the model, and nothing raises a signal on it.", t.name),
                "Decide a waiting decision with `decide`, and act on the record it's about instead.",
            )),
            _ => Err(Refusal::new(
                "sepias_own",
                format!("A {} is one of Sepia's own things, so this tool doesn't read it.", t.name),
                "Read one with `read`, list them with `query`, and count them with `metric`.",
            )),
        }))
    }

    /// Sepia's own types the reader may read, as the catalog lists a model's types, marked `builtin`.
    pub(crate) fn own_catalog(&self, call: &Call<'_>) -> Vec<Value> {
        let mut types: Vec<Value> = OWN_TYPES.iter().filter(|t| self.may_read_own(call.actor, t)).map(|t| own_described(t, true)).collect();
        // A model that names no kinds of document has none to show.
        if self.compiled.ontology.documents.is_empty() {
            for t in types.iter_mut().filter(|t| t["name"] == "Document") {
                for list in ["members", "key_properties"] {
                    if let Some(list) = t[list].as_array_mut() {
                        list.retain(|m| m != "kind" && m["name"] != "kind");
                    }
                }
            }
        }
        types
    }

    /// Sepia's own types and their members that match what was asked, for `search_model`.
    pub(crate) fn own_model_search(&self, call: &Call<'_>, words: &[String]) -> Vec<(usize, Value)> {
        let mut found = Vec::new();
        for t in OWN_TYPES.iter().filter(|t| self.may_read_own(call.actor, t)) {
            let named = tokens(t.name);
            let called = tokens(&t.aliases.join(" "));
            let meaning = tokens(t.meaning);
            let score: usize = words.iter().map(|w| 3 * usize::from(named.contains(w)) + 3 * usize::from(called.contains(w)) + usize::from(meaning.contains(w))).sum();
            if score > 0 {
                found.push((score + if named.as_slice() == words { 10 } else { 0 }, own_described(t, false)));
            }
            for (name, kind, meaning) in t.props.iter().map(|p| (p.name, p.ty, p.meaning)).chain(t.measures.iter().map(|m| (m.name, m.returns, m.meaning))) {
                let (n, m) = (tokens(name), tokens(meaning));
                let score: usize = words.iter().map(|w| 3 * usize::from(n.contains(w)) + usize::from(m.contains(w))).sum();
                if score > 1 {
                    found.push((score, json!({ "kind": "property", "name": format!("{}.{name}", t.name), "type": kind, "meaning": meaning, "builtin": true })));
                }
            }
        }
        found
    }

    pub(crate) fn own_type_names(&self, call: &Call<'_>) -> Vec<&'static str> {
        OWN_TYPES.iter().filter(|t| self.may_read_own(call.actor, t)).map(|t| t.name).collect()
    }

    /// Titles for any of these that are Sepia's own, as the reader may see them.
    pub(crate) fn own_titles(&mut self, call: &mut Call<'_>, objects: &[String], out: &mut Map<String, Value>) -> Result<(), Refusal> {
        let mut owns = Owns::default();
        for object in objects {
            let Some((ty, _)) = object.split_once('/') else { continue };
            if own_type(ty).is_none() {
                continue;
            }
            if let Some(title) = self.any_title(call, &mut owns, object)? {
                call.records.push(object.clone());
                out.insert(object.clone(), title);
            }
        }
        Ok(())
    }

    /// The semantic object of one of Sepia's own things, in the same seven parts as any record.
    fn own_read(&mut self, call: &mut Call<'_>, owns: &mut Owns, t: &'static OwnType, args: &Value) -> Result<Value, Refusal> {
        let given = string_arg(args, "object")?;
        let (_, id) = given.split_once('/').ok_or_else(|| Refusal::new("bad_object", format!("`{given}` isn't a record."), "Write a record as Type/id."))?;
        let own = self.own_one(call, owns, t, id)?;
        let object = format!("{}/{}", t.name, own.id);
        let wanted = super::object::wanted_parts(args)?;
        let first = args.get("first").and_then(Value::as_u64).map(|n| n as usize).unwrap_or(FIRST_PER_LINK).min(MOST_PER_LINK);
        call.records.push(object.clone());
        let part = |p: &str| super::object::part_id(&object, p);
        let item = |p: &str, i: &str| format!("{object}#{p}.{i}");
        let mut out = json!({ "object": object, "model_version": self.compiled.version });
        let mut keys = Map::new();
        for k in t.key {
            if let Some(v) = own.values.get(*k).or_else(|| own.measures.get(*k)) {
                keys.insert(k.to_string(), v.clone());
            }
        }
        out["identity"] = json!({
            "part": part("identity"),
            "object": object,
            "type": t.name,
            "meaning": t.meaning,
            "title": own.title,
            "key_values": keys,
            "state": { "source_missing": false, "quarantined": false },
            "builtin": true,
        });
        for p in &wanted {
            let value = match p.as_str() {
                "values" => {
                    let values: Vec<Value> = t
                        .props
                        .iter()
                        .map(|p| {
                            let mut v = json!({ "part": item("values", p.name), "name": p.name, "type": p.ty, "meaning": p.meaning, "value": own.values.get(p.name).cloned().unwrap_or(Value::Null), "source": { "system": "sepia", "table": t.table, "row": own.id } });
                            if p.written {
                                v["written"] = json!(true);
                            }
                            v
                        })
                        .collect();
                    json!({ "part": part("values"), "values": values })
                }
                "links" => {
                    let mut links = Vec::new();
                    for l in t.links {
                        let targets = own.links.get(l.name).cloned().unwrap_or_default();
                        // A decision that makes a record is about no record yet, so it has no link to one.
                        if l.to.is_none() && targets.is_empty() {
                            continue;
                        }
                        let mut shown = Vec::new();
                        for target in targets.iter().take(first) {
                            let title = self.any_title(call, owns, target)?.unwrap_or(Value::Null);
                            call.records.push(target.clone());
                            shown.push(json!({ "object": target, "title": title }));
                        }
                        // One that leads to records of several types names none of them.
                        let types: BTreeSet<&str> = targets.iter().filter_map(|o| o.split_once('/')).map(|(ty, _)| ty).collect();
                        let to = l.to.or_else(|| types.first().copied().filter(|_| types.len() == 1));
                        links.push(json!({
                            "part": item("links", l.name),
                            "link": l.name,
                            "to": to,
                            "cardinality": if l.many { "many" } else { "one" },
                            "meaning": l.meaning,
                            "count": targets.len(),
                            "first": shown,
                            "follow": { "tool": "linked", "args": { "object": object, "link": l.name } },
                        }));
                    }
                    json!({ "part": part("links"), "links": links })
                }
                "measures" => {
                    let measures: Vec<Value> = t
                        .measures
                        .iter()
                        .map(|m| {
                            let mut v = json!({ "part": item("measures", m.name), "name": m.name, "meaning": m.meaning, "returns": m.returns, "value": own.measures.get(m.name).cloned().unwrap_or(Value::Null), "read": { "tool": "compute", "args": { "object": object, "function": m.name } } });
                            if let Some(unit) = m.unit {
                                v["unit"] = json!(unit);
                            }
                            v
                        })
                        .collect();
                    json!({ "part": part("measures"), "measures": measures })
                }
                "signals" => json!({ "part": part("signals"), "open": [], "past": [] }),
                "history" => {
                    // Newest first. Two at the same moment, such as a decline and the end it brings, keep their order.
                    let mut events: Vec<(String, usize, Value)> = own
                        .history
                        .iter()
                        .enumerate()
                        .map(|(n, (key, at, event))| {
                            let mut event = event.clone();
                            event["part"] = json!(item("history", key));
                            (at.clone(), n, event)
                        })
                        .collect();
                    events.sort_by(|a, b| (&b.0, b.1).cmp(&(&a.0, a.1)));
                    json!({ "part": part("history"), "events": events.into_iter().map(|(_, _, e)| e).collect::<Vec<_>>() })
                }
                "actions" => json!({ "part": part("actions"), "actions": [], "runs": own.runs }),
                _ => continue,
            };
            let mut value = value;
            for (key, extra) in own.more.get(p.as_str()).into_iter().flatten() {
                value[key] = extra.clone();
            }
            out[p.as_str()] = value;
        }
        Ok(out)
    }

    /// One field of a record, by name: a value, a measure, a link's records, `count(link)`, or a value of what a `one`
    /// link to another of Sepia's own types leads to.
    fn own_field(&mut self, call: &mut Call<'_>, owns: &mut Owns, t: &'static OwnType, own: &Own, field: &str) -> Result<Value, Refusal> {
        if let Some(v) = own.values.get(field).or_else(|| own.measures.get(field)) {
            return Ok(v.clone());
        }
        if t.prop(field).is_some() || t.measure(field).is_some() {
            return Ok(Value::Null);
        }
        if let Some(inner) = field.strip_prefix("count(").and_then(|f| f.strip_suffix(')'))
            && t.link(inner).is_some_and(|l| l.many)
        {
            return Ok(json!(own.links.get(inner).map_or(0, Vec::len)));
        }
        if let Some(l) = t.link(field) {
            let targets = own.links.get(l.name).cloned().unwrap_or_default();
            return Ok(if l.many { json!(targets.into_iter().take(LONGEST_LIST).collect::<Vec<_>>()) } else { targets.first().map(|o| json!(o)).unwrap_or(Value::Null) });
        }
        if let Some((link, inner)) = field.split_once('.')
            && let Some(l) = t.link(link).filter(|l| !l.many)
            && let Some(target) = l.to.and_then(own_type)
            && (target.prop(inner).is_some() || target.measure(inner).is_some())
        {
            let Some(to) = own.links.get(l.name).and_then(|v| v.first()).cloned() else { return Ok(Value::Null) };
            let (_, id) = to.split_once('/').unwrap_or_default();
            let found = self.own_one(call, owns, target, id).ok();
            return Ok(found.and_then(|o| o.values.get(inner).or_else(|| o.measures.get(inner)).cloned()).unwrap_or(Value::Null));
        }
        Err(Refusal::new("unknown_field", format!("A {} has no `{field}`.", t.name), format!("Use one of: {}.", own_names(t).join(", "))))
    }

    /// The records of a set, picked out the way `query` picks a model's records: `ids`, words in `text`, the link it
    /// came by in `via`, and a `filter`, all over what the reader may see.
    fn own_set(&mut self, call: &mut Call<'_>, owns: &mut Owns, t: &'static OwnType, args: &Value) -> Result<(Vec<Own>, bool), Refusal> {
        // There can be any number of documents, so the store picks these out, and only a filter reads what it found.
        if t.name == "Document" {
            let (mut set, more) = self.documents_set(call, args)?;
            in_iso(t.name, &mut set);
            self.own_filtered(owns, t, args, &mut set)?;
            return Ok((set, more));
        }
        self.own_rows(call, owns, t.name)?;
        let (mut set, more) = owns.rows.get(t.name).map(|(rows, more)| (rows.clone(), *more)).unwrap_or_default();
        if let Some(ids) = args.get("ids").filter(|v| !v.is_null()) {
            let ids: BTreeSet<&str> = ids.as_array().ok_or_else(|| Refusal::new("bad_ids", "`ids` is a list of record ids.", "Give `ids` as a list of ids."))?.iter().filter_map(Value::as_str).collect();
            set.retain(|o| ids.contains(o.id.as_str()));
        }
        if let Some(text) = optional_string(args, "text").map(str::trim).filter(|s| !s.is_empty()) {
            let words = text.to_lowercase();
            set.retain(|o| own_words(t, o).contains(&words));
        }
        if let Some(via) = args.get("via").filter(|v| !v.is_null()) {
            let (to, ids) = self.own_via(call, owns, via, 1, Some(t.name))?;
            if to != t.name {
                return Err(Refusal::new("wrong_type", format!("That link leads to {to}, not {}.", t.name), format!("Ask for type `{to}`.")));
            }
            set.retain(|o| ids.contains(&o.id));
        }
        self.own_filtered(owns, t, args, &mut set)?;
        Ok((set, more))
    }

    /// Keeps the records of a set its `filter` holds for.
    fn own_filtered(&mut self, owns: &mut Owns, t: &'static OwnType, args: &Value, set: &mut Vec<Own>) -> Result<(), Refusal> {
        if let Some(filter) = optional_string(args, "filter") {
            let today = self.clock(owns)?;
            let expr = own_cel::parse(filter, &Fields { t, own: None, clock: today }, "filter")?;
            set.retain(|o| own_cel::holds(&expr, &Fields { t, own: Some(o), clock: today }));
        }
        Ok(())
    }

    /// The ids a link leads to from every record of a set of Sepia's own things, and the type they're of: `wanted`, when
    /// the link leads to records of several types and that's one of them.
    pub(crate) fn own_via(&mut self, call: &mut Call<'_>, owns: &mut Owns, via: &Value, hop: usize, wanted: Option<&str>) -> Result<(String, BTreeSet<String>), Refusal> {
        if hop > 6 {
            return Err(Refusal::new("too_many_hops", "A query can follow at most 6 links.", "Follow fewer links."));
        }
        let from = string_arg(via, "type")?;
        let link = string_arg(via, "link")?;
        let t = self.readable_own(call, from)?;
        let l = t.link(link).ok_or_else(|| Refusal::new("unknown_link", format!("{from} has no link `{link}`."), "Use a link from the type's catalog."))?;
        let (set, _) = self.own_set(call, owns, t, via)?;
        let mut targets: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for o in &set {
            for object in o.links.get(l.name).into_iter().flatten() {
                if let Some((ty, id)) = object.split_once('/') {
                    targets.entry(ty.to_string()).or_default().insert(id.to_string());
                }
            }
        }
        let to = match l.to {
            Some(to) => to.to_string(),
            // A decision's or a signal's record can be of any type, so the set goes to the one type they share.
            None if targets.len() <= 1 => targets.keys().next().cloned().unwrap_or_default(),
            None if wanted.is_some_and(|ty| targets.contains_key(ty)) => wanted.unwrap_or_default().to_string(),
            None => return Err(Refusal::new("mixed_types", format!("These lead to records of {} types.", targets.len()), "Narrow the set to one `record_type` first.")),
        };
        Ok((to.clone(), targets.remove(&to).unwrap_or_default()))
    }

    /// How many of one of Sepia's own types there are for the reader, as its list says.
    pub(super) fn own_total(&mut self, call: &mut Call<'_>, owns: &mut Owns, name: &str) -> Result<Value, Refusal> {
        let t = self.readable_own(call, name)?;
        Ok(self.own_query(call, owns, t, &json!({ "limit": 1, "fields": [] }))?["total"].take())
    }

    fn own_query(&mut self, call: &mut Call<'_>, owns: &mut Owns, t: &'static OwnType, args: &Value) -> Result<Value, Refusal> {
        let limit = args.get("limit").and_then(Value::as_u64).map(|n| n as usize).unwrap_or(DEFAULT_LIMIT).clamp(1, MOST_LIMIT);
        let offset = args.get("offset").and_then(Value::as_u64).unwrap_or(0) as usize;
        // A page of decisions, newest first, as a list and every count reads them: each run is checked, and only the
        // page is read in full, so a count doesn't read every run there is.
        let (page, total, more) = if t.name == "Decision" && only_paged(args) {
            let (ids, more) = self.listed_runs(call)?;
            let wanted: Vec<i64> = ids.iter().skip(offset).take(limit).copied().collect();
            let page = if wanted.is_empty() { Vec::new() } else { self.decisions_of(call, owns, Runs::Ids(&wanted))? };
            (page, ids.len(), more)
        } else if t.name == "Document" && ["filter", "sort"].iter().all(|k| args.get(*k).is_none_or(Value::is_null)) {
            // Documents newest first, a page at a time, however many there are.
            let wheres = self.documents_picked(call, args)?;
            let mut page = self.load_documents(call, &wheres, limit, offset)?;
            in_iso(t.name, &mut page);
            (page, self.documents_counted(&wheres)?, false)
        } else {
            let (mut set, more) = self.own_set(call, owns, t, args)?;
            if let Some(sort) = optional_string(args, "sort") {
                let clock = self.clock(owns)?;
                let expr = own_cel::parse(sort, &Fields { t, own: None, clock }, "sort")?;
                let descending = args.get("descending").and_then(Value::as_bool).unwrap_or(false);
                let mut keyed: Vec<(Ev, Own)> = set.into_iter().map(|o| (own_cel::eval(&expr, &Fields { t, own: Some(&o), clock }), o)).collect();
                // Empty values go last either way, as for a model's types.
                keyed.sort_by(|(a, _), (b, _)| match (a, b) {
                    (Ev::Null, Ev::Null) => std::cmp::Ordering::Equal,
                    (Ev::Null, _) => std::cmp::Ordering::Greater,
                    (_, Ev::Null) => std::cmp::Ordering::Less,
                    _ => {
                        let order = own_cel::compare(a, b).unwrap_or(std::cmp::Ordering::Equal);
                        if descending { order.reverse() } else { order }
                    }
                });
                set = keyed.into_iter().map(|(_, o)| o).collect();
            }
            let total = set.len();
            (set.into_iter().skip(offset).take(limit).collect::<Vec<_>>(), total, more)
        };
        let fields: Vec<String> = match args.get("fields").and_then(Value::as_array) {
            Some(list) => list.iter().filter_map(Value::as_str).map(str::to_string).collect(),
            None => t.key.iter().map(|k| k.to_string()).collect(),
        };
        let mut records = Vec::new();
        for o in &page {
            let mut values = Map::new();
            for f in &fields {
                values.insert(f.clone(), self.own_field(call, owns, t, o, f)?);
            }
            let object = format!("{}/{}", t.name, o.id);
            call.records.push(object.clone());
            records.push(json!({ "object": object, "title": o.title, "fields": values }));
        }
        let mut out = json!({ "type": t.name, "total": total, "returned": records.len(), "records": records, "counts_only_what_you_may_read": true });
        if more {
            out["more"] = json!(true);
        }
        Ok(out)
    }

    fn own_search(&mut self, call: &mut Call<'_>, owns: &mut Owns, t: &'static OwnType, args: &Value) -> Result<Value, Refusal> {
        let asked = string_arg(args, "query")?.trim().to_lowercase();
        let words: Vec<String> = asked.split_whitespace().map(str::to_string).collect();
        // Documents are found by their names among all of them, not only the newest.
        if t.name == "Document" {
            let found = self.documents_set(call, &json!({ "text": asked }))?;
            owns.rows.insert(t.name, found);
        }
        self.own_rows(call, owns, t.name)?;
        let mut found: Vec<(usize, &Own)> = Self::rows_of(owns, t.name)
            .iter()
            .filter_map(|o| {
                let text = own_words(t, o);
                let whole = text.contains(&asked);
                let all = !words.is_empty() && words.iter().all(|w| text.contains(w.as_str()));
                (whole || all).then_some((usize::from(!whole), o))
            })
            .collect();
        found.sort_by_key(|(rank, _)| *rank);
        let more = found.len() > MOST_FOUND;
        let results: Vec<Value> = found.iter().take(MOST_FOUND).map(|(_, o)| json!({ "object": format!("{}/{}", t.name, o.id), "title": o.title, "matched": ["words"] })).collect();
        for r in &results {
            call.records.push(r["object"].as_str().unwrap_or_default().to_string());
        }
        let mut out = json!({ "results": results });
        if more {
            out["more"] = json!(true);
        }
        Ok(out)
    }

    fn own_linked(&mut self, call: &mut Call<'_>, owns: &mut Owns, t: &'static OwnType, args: &Value) -> Result<Value, Refusal> {
        let given = string_arg(args, "object")?;
        let link = string_arg(args, "link")?;
        let (_, id) = given.split_once('/').unwrap_or_default();
        let own = self.own_one(call, owns, t, id)?;
        let l = t.link(link).ok_or_else(|| Refusal::new("unknown_link", format!("{} has no link `{link}`.", t.name), "Use a link from the type's catalog."))?;
        let targets = own.links.get(l.name).cloned().unwrap_or_default();
        match l.to.and_then(own_type) {
            Some(target) => {
                let ids: Vec<Value> = targets.iter().filter_map(|o| o.split_once('/')).map(|(_, id)| json!(id)).collect();
                let mut asked = args.clone();
                asked["type"] = json!(target.name);
                asked["ids"] = json!(ids);
                self.own_query(call, owns, target, &asked)
            }
            None => {
                let mut records = Vec::new();
                for object in &targets {
                    if let Some(title) = self.any_title(call, owns, object)? {
                        call.records.push(object.clone());
                        records.push(json!({ "object": object, "title": title, "fields": {} }));
                    }
                }
                let ty = targets.first().and_then(|o| o.split_once('/')).map(|(ty, _)| ty.to_string());
                Ok(json!({ "type": ty, "total": records.len(), "returned": records.len(), "records": records }))
            }
        }
    }

    /// The records around a document in the graph: what it's filed on, and what it mentions, of those the reader may read.
    fn document_around(&mut self, call: &mut Call<'_>, owns: &mut Owns, t: &'static OwnType, args: &Value) -> Result<Value, Refusal> {
        let given = string_arg(args, "object")?;
        let (_, id) = given.split_once('/').unwrap_or_default();
        let own = self.own_one(call, owns, t, id)?;
        let object = format!("{}/{}", t.name, own.id);
        let per_link = args.get("per_link").and_then(Value::as_u64).unwrap_or(25).clamp(1, 100) as usize;
        let only: Option<Vec<&str>> = args.get("links").and_then(Value::as_array).map(|l| l.iter().filter_map(Value::as_str).collect());
        call.records.push(object.clone());
        let mut links = Vec::new();
        for l in t.links.iter().filter(|l| only.as_ref().is_none_or(|o| o.contains(&l.name))) {
            let mut by_type: BTreeMap<&str, Vec<&String>> = BTreeMap::new();
            for target in own.links.get(l.name).into_iter().flatten() {
                by_type.entry(target.split_once('/').map_or("", |(ty, _)| ty)).or_default().push(target);
            }
            for (ty, targets) in by_type {
                let mut records = Vec::new();
                for target in targets.iter().take(per_link) {
                    let title = self.any_title(call, owns, target)?.unwrap_or(Value::Null);
                    call.records.push(target.to_string());
                    let ids = [target[ty.len() + 1..].to_string()];
                    let flags = self.flags_on(call, ty, &ids)?.remove(&ids[0]).unwrap_or_default();
                    records.push(json!({ "object": target, "title": title, "flags": flags }));
                }
                links.push(json!({ "link": l.name, "to": ty, "cardinality": "many", "total": targets.len(), "records": records }));
            }
        }
        Ok(json!({ "object": object, "type": t.name, "title": own.title, "flags": [], "links": links }))
    }

    fn own_compute(&mut self, call: &mut Call<'_>, owns: &mut Owns, t: &'static OwnType, args: &Value) -> Result<Value, Refusal> {
        let given = string_arg(args, "object")?;
        let function = string_arg(args, "function")?;
        let (_, id) = given.split_once('/').unwrap_or_default();
        let own = self.own_one(call, owns, t, id)?;
        let m = t.measure(function).ok_or_else(|| Refusal::new("unknown_function", format!("A {} has no measure `{function}`.", t.name), format!("Use one of: {}.", t.measures.iter().map(|m| m.name).collect::<Vec<_>>().join(", "))))?;
        let object = format!("{}/{}", t.name, own.id);
        call.records.push(object.clone());
        Ok(json!({ "object": object, "function": m.name, "value": own.measures.get(m.name).cloned().unwrap_or(Value::Null) }))
    }

    /// A metric over a set of Sepia's own things: how many there are, or one of the type's own, by a group if asked.
    fn own_metric(&mut self, call: &mut Call<'_>, owns: &mut Owns, t: &'static OwnType, args: &Value) -> Result<Value, Refusal> {
        let name = string_arg(args, "name")?;
        let (_, function) = name.split_once('.').ok_or_else(|| Refusal::new("unknown_metric", format!("There's no metric `{name}`."), "Name it as Type.function."))?;
        let (meaning, unit) = match t.metrics.iter().find(|m| m.name == function) {
            Some(m) => (m.meaning, m.unit),
            None if function == "count" => ("How many of these records there are.", None),
            None => return Err(Refusal::new("unknown_metric", format!("There's no metric `{name}` that you can read."), format!("Use {}.count{}.", t.name, t.metrics.iter().map(|m| format!(" or {}.{}", t.name, m.name)).collect::<String>()))),
        };
        let mut out = json!({ "metric": name, "meaning": meaning, "counts_only_what_you_may_read": true });
        if let Some(unit) = unit {
            out["unit"] = json!(unit);
        }
        // How many documents there are is counted by the store, past the most a set reads.
        if t.name == "Document" && function == "count" && ["filter", "group_by"].iter().all(|k| args.get(*k).is_none_or(Value::is_null)) {
            let wheres = self.documents_picked(call, args)?;
            out["value"] = json!(self.documents_counted(&wheres)?);
            return Ok(out);
        }
        let (set, _) = self.own_set(call, owns, t, args)?;
        let Some(group_by) = optional_string(args, "group_by") else {
            out["value"] = own_set_value(function, &set.iter().collect::<Vec<_>>());
            return Ok(out);
        };
        let clock = self.clock(owns)?;
        let expr = own_cel::parse(group_by, &Fields { t, own: None, clock }, "group")?;
        let mut groups: BTreeMap<String, (Value, Vec<&Own>)> = BTreeMap::new();
        for o in &set {
            let key = ev_json(own_cel::eval(&expr, &Fields { t, own: Some(o), clock }));
            groups.entry(key.to_string()).or_insert_with(|| (key, Vec::new())).1.push(o);
        }
        let total = groups.len();
        let mut listed: Vec<(Value, Value, Option<Value>)> = Vec::new();
        for (_, (key, members)) in groups {
            let title = match key.as_str() {
                Some(object) if object.contains('/') => self.any_title(call, owns, object)?,
                _ => None,
            };
            listed.push((key, own_set_value(function, &members), title));
        }
        listed.sort_by(|a, b| b.1.as_f64().unwrap_or(f64::MIN).total_cmp(&a.1.as_f64().unwrap_or(f64::MIN)).then_with(|| a.0.to_string().cmp(&b.0.to_string())));
        let groups: Vec<Value> = listed
            .into_iter()
            .take(LONGEST_LIST)
            .map(|(group, value, title)| {
                let mut entry = json!({ "group": group, "value": value });
                if let Some(title) = title {
                    entry["title"] = title;
                }
                entry
            })
            .collect();
        out["groups"] = json!(groups);
        out["groups_total"] = json!(total);
        Ok(out)
    }

    /// How the values of a set spread, for Explore, in the same shape as for a model's types.
    fn own_spread(&mut self, call: &mut Call<'_>, owns: &mut Owns, t: &'static OwnType, args: &Value) -> Result<Value, Refusal> {
        let top = args.get("top").and_then(Value::as_u64).map(|n| n as usize).unwrap_or(5).clamp(1, 12);
        let (set, _) = self.own_set(call, owns, t, args)?;
        let by: Vec<String> = match args.get("by").and_then(Value::as_array) {
            Some(list) => list.iter().filter_map(Value::as_str).map(str::to_string).take(16).collect(),
            None => t
                .props
                .iter()
                .filter(|p| !p.written && (matches!(p.ty, "enum" | "boolean") || (p.ty == "string" && t.key.contains(&p.name))))
                .map(|p| p.name.to_string())
                .chain(t.links.iter().filter(|l| !l.many && l.to.is_some()).map(|l| l.name.to_string()))
                .take(8)
                .collect(),
        };
        let mut spreads = Vec::new();
        for path in by {
            let kind = t.kind_of(&path).or_else(|| t.link(&path).filter(|l| !l.many).map(|_| "link"));
            let Some(kind) = kind else {
                return Err(Refusal::new("unknown_member", format!("A {} has no `{path}`.", t.name), format!("Use one of: {}.", own_names(t).join(", "))));
            };
            if t.prop(&path).is_some_and(|p| p.written) {
                call.withheld.push(format!("{}.{path}", t.name));
                spreads.push(json!({ "by": path, "cant_spread": "It's written by someone, so it isn't counted by value." }));
                continue;
            }
            let value_of = |o: &Own| -> Value {
                match kind {
                    "link" => o.links.get(path.as_str()).and_then(|l| l.first()).map(|s| json!(s)).unwrap_or(Value::Null),
                    _ => o.values.get(&path).or_else(|| o.measures.get(&path)).cloned().unwrap_or(Value::Null),
                }
            };
            match kind {
                "enum" | "boolean" | "string" | "link" => {
                    let mut counts: BTreeMap<String, (Value, i64)> = BTreeMap::new();
                    for o in &set {
                        let v = value_of(o);
                        counts.entry(v.to_string()).or_insert((v, 0)).1 += 1;
                    }
                    let mut ordered: Vec<(Value, i64)> = counts.into_values().collect();
                    ordered.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.to_string().cmp(&b.0.to_string())));
                    let all: i64 = ordered.iter().map(|(_, n)| n).sum();
                    let groups = ordered.len();
                    let mut values = Vec::new();
                    let mut shown = 0;
                    for (v, n) in ordered.into_iter().take(top) {
                        shown += n;
                        let mut entry = json!({ "value": v, "count": n });
                        if kind == "link"
                            && let Some(object) = v.as_str()
                        {
                            entry["title"] = self.any_title(call, owns, object)?.unwrap_or(Value::Null);
                        }
                        values.push(entry);
                    }
                    let mut spread = json!({ "by": path, "shape": "values", "values": values });
                    if groups > values.len() {
                        spread["more"] = json!({ "values": groups - values.len(), "count": all - shown });
                    }
                    spreads.push(spread);
                }
                "integer" | "decimal" => {
                    let whole = kind == "integer";
                    let numbers: Vec<f64> = set.iter().filter_map(|o| value_of(o).as_f64()).collect();
                    let empty = set.len() - numbers.len();
                    spreads.push(json!({ "by": path, "shape": "ranges", "date": false, "whole": whole, "ranges": ranges(&numbers, whole), "empty": empty, "withheld_count": 0 }));
                }
                _ => spreads.push(json!({ "by": path, "cant_spread": "It can't be counted by value. Count by a yes or no, a choice, a name, a number or a `one` link." })),
            }
        }
        Ok(json!({ "type": t.name, "total": set.len(), "spreads": spreads, "counts_only_what_you_may_read": true }))
    }
}

/// Numbers cut into ranges with round edges, as a model's spread does.
fn ranges(numbers: &[f64], whole: bool) -> Vec<Value> {
    let (Some(low), Some(high)) = (numbers.iter().cloned().reduce(f64::min), numbers.iter().cloned().reduce(f64::max)) else { return Vec::new() };
    let mut distinct: Vec<f64> = numbers.to_vec();
    distinct.sort_by(f64::total_cmp);
    distinct.dedup();
    let edges: Vec<f64> = if whole && distinct.len() <= 6 && high - low < 24.0 {
        let mut edges = distinct.clone();
        edges.push(high + 1.0);
        edges
    } else if low == high {
        vec![low, low + 1.0]
    } else {
        let step = super::explore::round_step(low, high, whole);
        let start = (low / step).floor() * step;
        let n = ((high - start) / step).floor() as usize + 1;
        (0..=n).map(|i| start + step * i as f64).collect()
    };
    let shown = |n: f64| if whole { json!(n as i64) } else { json!(n) };
    edges
        .windows(2)
        .filter_map(|w| {
            let count = numbers.iter().filter(|n| **n >= w[0] && **n < w[1]).count();
            (count > 0).then(|| json!({ "from": shown(w[0]), "to": shown(w[1]), "count": count }))
        })
        .collect()
}

/// A set's value for one of a type's metrics.
fn own_set_value(function: &str, set: &[&Own]) -> Value {
    let count = |name: &str, what: &str| set.iter().filter(|o| o.values.get(name).is_some_and(|v| v == what)).count();
    match function {
        "approval_rate" => {
            let (approved, declined) = (count("decision", "approved"), count("decision", "declined"));
            if approved + declined == 0 { Value::Null } else { rounded(approved as f64 / (approved + declined) as f64, 3) }
        }
        "average_hours_to_decide" => {
            let hours: Vec<f64> = set.iter().filter_map(|o| o.measures.get("hours_to_decide").and_then(Value::as_f64)).collect();
            if hours.is_empty() { Value::Null } else { rounded(hours.iter().sum::<f64>() / hours.len() as f64, 1) }
        }
        "closed_rate" => {
            let (closed, open) = (count("effect", "closed"), count("effect", "open"));
            if closed + open == 0 { Value::Null } else { rounded(closed as f64 / (closed + open) as f64, 3) }
        }
        "without_text" => json!(set.iter().filter(|o| o.values.get("has_text") == Some(&json!(false))).count()),
        "open_count" => json!(set.iter().filter(|o| o.values.get("open") == Some(&json!(true))).count()),
        "unhealthy_count" => json!(set.iter().filter(|o| o.values.get("healthy") == Some(&json!(false))).count()),
        "rows_in_quarantine_total" => json!(set.iter().filter_map(|o| o.measures.get("rows_in_quarantine").and_then(Value::as_i64)).sum::<i64>()),
        "quarantined_total" => json!(set.iter().filter_map(|o| o.values.get("quarantined").and_then(Value::as_i64)).sum::<i64>()),
        _ => json!(set.len()),
    }
}

fn ev_json(ev: Ev) -> Value {
    match ev {
        Ev::Null => Value::Null,
        Ev::Bool(b) => json!(b),
        Ev::Num(n) => json!(n),
        Ev::Str(s) | Ev::Rec(s) => json!(s),
        Ev::Date(d) => json!(own_cel::date_text(d)),
        Ev::Time(d, _) => json!(own_cel::date_text(d)),
        Ev::List(items) => json!(items.into_iter().map(ev_json).collect::<Vec<_>>()),
    }
}

/// The words a person would type to find a record: its title and the key values nobody wrote, in lower case.
fn own_words(t: &OwnType, o: &Own) -> String {
    let mut text = plain(&o.title).unwrap_or_default();
    for k in t.key {
        if t.prop(k).is_some_and(|p| !p.written && matches!(p.ty, "string" | "enum"))
            && let Some(v) = o.values.get(*k).and_then(plain)
        {
            text.push(' ');
            text.push_str(&v);
        }
    }
    text.push(' ');
    text.push_str(&o.id);
    text.to_lowercase()
}

fn own_names(t: &OwnType) -> Vec<String> {
    t.props.iter().map(|p| p.name.to_string()).chain(t.measures.iter().map(|m| m.name.to_string())).chain(t.links.iter().map(|l| if l.many { format!("count({})", l.name) } else { l.name.to_string() })).collect()
}

/// A type as the catalog and `search_model` describe it. The catalog also has what a screen lays itself out from.
fn own_described(t: &OwnType, for_screens: bool) -> Value {
    let mut members: Vec<Value> = Vec::new();
    for p in t.props {
        let mut m = json!({ "name": p.name, "kind": "property", "type": p.ty, "meaning": p.meaning });
        if !p.values.is_empty() {
            m["values"] = json!(p.values);
            if for_screens && p.values.contains(&"pdf") {
                m["value_labels"] = json!({ "pdf": "PDF" });
            }
        }
        if let Some(unit) = p.unit {
            m["unit"] = json!(unit);
        }
        if p.written {
            m["written"] = json!(true);
        }
        members.push(m);
    }
    for l in t.links {
        let mut m = json!({ "name": l.name, "kind": "link", "cardinality": if l.many { "many" } else { "one" }, "meaning": l.meaning });
        if let Some(to) = l.to {
            m["to"] = json!(to);
        }
        members.push(m);
    }
    for f in t.measures {
        let mut m = json!({ "name": f.name, "kind": "function", "returns": f.returns, "meaning": f.meaning });
        if let Some(unit) = f.unit {
            m["unit"] = json!(unit);
        }
        members.push(m);
    }
    for f in t.metrics.iter().chain(std::iter::once(&Measure { name: "count", returns: "integer", unit: None, meaning: "How many of these records there are." })) {
        members.push(json!({ "name": f.name, "kind": "metric", "returns": f.returns, "meaning": f.meaning }));
    }
    let mut out = json!({ "kind": "type", "name": t.name, "meaning": t.meaning, "aliases": t.aliases, "builtin": true, "members": members, "members_you_cant_read": 0 });
    if for_screens {
        out["title"] = json!("title");
        out["actions"] = json!([]);
        out["rules"] = json!([]);
        out["key_properties"] = json!(t.key);
        out["shows_first"] = json!({ "parts": t.first, "measures": t.measures.iter().take(5).map(|m| m.name).collect::<Vec<_>>() });
        out["questions"] = json!(t.questions);
    }
    out
}

/// What a condition sees of one record, or, with no record, what it may name.
struct Fields<'o> {
    t: &'static OwnType,
    own: Option<&'o Own>,
    clock: (i64, f64),
}

impl own_cel::Scope for Fields<'_> {
    fn name(&self, name: &str) -> Option<Name> {
        // A list sorts by its title, as for a model's types.
        if name == "title" || self.t.kind_of(name).is_some() {
            return Some(Name::Value);
        }
        self.t.link(name).map(|l| if l.many { Name::Many } else { Name::One })
    }

    fn refused(&self, name: &str) -> Option<String> {
        self.t.prop(name).filter(|p| p.written).map(|_| "it's written by someone, and can hold what you may not read.".to_string())
    }

    fn value(&self, name: &str) -> Ev {
        let Some(own) = self.own else { return Ev::Null };
        if let Some(l) = self.t.link(name).filter(|l| !l.many) {
            return own.links.get(l.name).and_then(|v| v.first()).map(|o| Ev::Rec(o.clone())).unwrap_or(Ev::Null);
        }
        if name == "title" && self.t.kind_of(name).is_none() {
            return plain(&own.title).map(Ev::Str).unwrap_or(Ev::Null);
        }
        let kind = self.t.kind_of(name).unwrap_or("string");
        own.values.get(name).or_else(|| own.measures.get(name)).map(|v| own_cel::from_json(v, kind)).unwrap_or(Ev::Null)
    }

    fn count(&self, name: &str) -> Ev {
        self.own.map(|o| Ev::Num(o.links.get(name).map_or(0, Vec::len) as f64)).unwrap_or(Ev::Null)
    }

    fn today(&self) -> i64 {
        self.clock.0
    }

    fn now(&self) -> (i64, f64) {
        self.clock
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
