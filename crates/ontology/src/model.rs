//! The language as Rust types, one struct per section of the spec.

use indexmap::IndexMap;
use std::collections::BTreeSet;

#[derive(Debug, Default)]
pub struct Ontology {
    pub language: String,
    pub levels: Vec<String>,
    pub compartments: Vec<String>,
    pub interfaces: IndexMap<String, Interface>,
    pub documents: IndexMap<String, DocumentKind>,
    /// Capabilities this file declares, beside the standard ones (`0.2`).
    pub capabilities: IndexMap<String, Capability>,
    /// The capabilities whatever runs this needs connected, and the ones it uses when they are (`0.2`).
    pub needs_capability: Vec<String>,
    pub optional_capability: Vec<String>,
    pub object_types: IndexMap<String, ObjectType>,
}

impl Ontology {
    /// Whether the file is written in language `0.2`, which says what an app means as well as what its things are.
    pub fn is_0_2(&self) -> bool {
        self.language == "0.2"
    }
}

/// A named contract a connected system can meet, such as `mailbox` or `blob_store`: what it's for, the operations
/// every system meeting it offers, and the standard interfaces the types it fills implement. A pack asks for a
/// capability, never for a vendor.
#[derive(Debug, Default, Clone)]
pub struct Capability {
    pub meaning: String,
    pub operations: IndexMap<String, Operation>,
    pub fills: Vec<String>,
}

#[derive(Debug, Default, Clone)]
pub struct Interface {
    pub meaning: String,
    pub properties: IndexMap<String, Property>,
    pub links: IndexMap<String, Link>,
    pub functions: IndexMap<String, Function>,
    pub actions: Vec<String>,
}

#[derive(Debug, Default)]
pub struct DocumentKind {
    pub meaning: String,
    pub read: Requirement,
}

#[derive(Debug, Default)]
pub struct ObjectType {
    pub meaning: String,
    pub aliases: Vec<String>,
    pub title: String,
    /// The icon a person's screens draw for it, as one word, if the model names one.
    pub icon: Option<String>,
    pub key_properties: Vec<String>,
    pub shows_first: ShowsFirst,
    /// When one of these happened: a moment, or a span from one time to another. Without it, a record isn't placed in
    /// time by anything that draws a timeline.
    pub when: Option<When>,
    pub identity: Vec<Vec<String>>,
    pub implements: Vec<Implements>,
    pub properties: IndexMap<String, Property>,
    pub links: IndexMap<String, Link>,
    pub functions: IndexMap<String, Function>,
    pub rules: IndexMap<String, Rule>,
    pub actions: IndexMap<String, Action>,
    pub security: Security,
    pub tests: Vec<Test>,
}

/// What a person's page for one of these records shows first: some of its record's parts, in order, and its
/// record functions that matter most. It shapes only that page, never what an agent reads.
#[derive(Debug, Default, Clone)]
pub struct ShowsFirst {
    pub parts: Vec<String>,
    pub measures: Vec<String>,
}

/// When a record happened, by the properties or record functions that hold it, each a `date` or a `timestamp`.
#[derive(Debug, Clone, PartialEq)]
pub enum When {
    /// A moment, such as when a transfer was seen.
    At(String),
    /// A span, such as a voyage from loading to discharge. A record whose `to` is empty is still going.
    Span { from: String, to: String },
}

impl When {
    /// The members it names, the moment's or the span's start first.
    pub fn members(&self) -> Vec<&str> {
        match self {
            When::At(at) => vec![at.as_str()],
            When::Span { from, to } => vec![from.as_str(), to.as_str()],
        }
    }
}

#[derive(Debug, Default)]
pub struct Implements {
    pub interface: String,
    pub map: IndexMap<String, String>,
}

#[derive(Debug, Default, Clone)]
pub struct Property {
    pub ty: String,
    pub meaning: String,
    pub unit: Option<String>,
    pub aliases: Vec<String>,
    pub search: String,
    pub required: bool,
    pub values: Vec<String>,
    pub of: Option<String>,
    /// It holds a person's personal data, such as their name, email or phone, so erasing that person under the GDPR
    /// blanks it.
    pub personal: bool,
}

#[derive(Debug, Default, Clone)]
pub struct Link {
    pub to: String,
    pub cardinality: String,
    pub inverse: String,
    pub inverse_cardinality: String,
    pub required: bool,
    pub meaning: String,
    pub aliases: Vec<String>,
}

#[derive(Debug, Default, Clone)]
pub struct Function {
    pub returns: String,
    pub of: Option<String>,
    pub expression: String,
    pub meaning: String,
    pub over: String,
    pub unit: Option<String>,
    pub aliases: Vec<String>,
}

#[derive(Debug, Default)]
pub struct Rule {
    pub kind: String,
    pub meaning: String,
    pub must: Option<String>,
    pub when: Option<String>,
    pub severity: Option<String>,
    pub suggests: Vec<String>,
    pub aliases: Vec<String>,
    /// For a threshold: the metric of this type it watches.
    pub measure: Option<String>,
    /// For a threshold: what it groups the records by, a property or a path of `one` links, as a metric groups.
    pub by: Option<String>,
    /// For a threshold: which records it counts, as a condition on one record.
    pub filter: Option<String>,
    /// For a threshold: the line it crosses, going above it or below it.
    pub above: Option<f64>,
    pub below: Option<f64>,
    /// For a flag: what's at stake on the record it's raised on, as a number, so flags can be ranked and summed by it.
    pub value: Option<String>,
}

#[derive(Debug, Default)]
pub struct Action {
    pub meaning: String,
    pub use_when: String,
    pub context: Vec<String>,
    pub params: IndexMap<String, Param>,
    pub allowed_if: Option<String>,
    pub target: String,
    pub effects: Vec<Effect>,
    pub on_done: Vec<Effect>,
    pub undo: Undo,
    pub aliases: Vec<String>,
    /// How long a run that needs no approval waits before it goes ahead, so it can be stopped (`0.2`).
    pub delay_seconds: Option<i64>,
    /// Running this action freezes its record, and the parts named, so only its corrections run on it after (`0.2`).
    pub freeze: Option<Freeze>,
    /// The number a run gives its record, the next of a run of numbers without gaps (`0.2`).
    pub sequence: Option<Sequence>,
    /// The document a run makes from its record, as it was frozen (`0.2`).
    pub render: Option<Render>,
    /// The capability the rendered document is filed in, such as `blob_store` (`0.2`).
    pub archive_to: Option<String>,
    /// A page people without an account open to run this action (`0.2`).
    pub public: Option<Public>,
}

impl Action {
    /// Whether the action uses anything that came with language `0.2`.
    pub fn uses_0_2(&self) -> bool {
        self.delay_seconds.is_some()
            || self.freeze.is_some()
            || self.sequence.is_some()
            || self.render.is_some()
            || self.archive_to.is_some()
            || self.public.is_some()
            || self.effects.iter().chain(self.on_done.iter()).any(|e| matches!(e, Effect::Delete(_)))
    }
}

/// What freezing a record keeps still: the links to many whose records are frozen with it, and the actions that may
/// still run on it, such as recording a payment.
#[derive(Debug, Default, Clone)]
pub struct Freeze {
    pub parts: Vec<String>,
    pub corrections: Vec<String>,
}

/// A run of numbers without gaps: the string property a number goes in, and its pattern, such as `RE-{YYYY}-{0000}`.
#[derive(Debug, Default, Clone)]
pub struct Sequence {
    pub property: String,
    pub pattern: String,
}

/// A document made from a frozen record: its template, what else the template reads, an e-invoice inside it, and the
/// name its file is given.
#[derive(Debug, Default, Clone)]
pub struct Render {
    pub template: String,
    pub include: Vec<String>,
    pub einvoice: Option<Einvoice>,
    pub file_name: Option<String>,
}

#[derive(Debug, Default, Clone)]
pub struct Einvoice {
    pub profile: String,
    pub template: String,
}

/// A page people without an account may open: signing a frozen record, or a form that makes a record.
#[derive(Debug, Default, Clone)]
pub struct Public {
    /// `sign` or `request`.
    pub kind: String,
    pub name: String,
    pub label: String,
    pub summary: Option<String>,
    /// For `sign`: where on the record the signer's name and email address are.
    pub signer_name: Option<String>,
    pub signer_email: Option<String>,
    /// For `sign`: the record's own values the page shows, as they were frozen.
    pub shows: Vec<String>,
    /// For `sign`: the template of the protocol page added to the signed document.
    pub template: Option<String>,
    /// For `request`: the action's parameters the form asks for, each with the label it shows.
    pub fields: Vec<PublicField>,
    /// For `request`: the parameters the form sets itself, as plain values.
    pub set: IndexMap<String, serde_json::Value>,
}

#[derive(Debug, Default, Clone)]
pub struct PublicField {
    pub param: String,
    pub label: String,
}

#[derive(Debug, Default, Clone)]
pub struct Param {
    pub ty: String,
    pub meaning: String,
    pub required: bool,
    pub unit: Option<String>,
    pub values: Vec<String>,
    pub of: Option<String>,
    pub security: Option<Requirement>,
}

#[derive(Debug, Clone)]
pub enum Effect {
    Set(IndexMap<String, String>),
    Link(IndexMap<String, String>),
    Unlink(IndexMap<String, String>),
    Create { ty: String, set: IndexMap<String, String>, link: IndexMap<String, String> },
    Call { system: String, operation: String, with: IndexMap<String, String> },
    ForEach { path: String, set: IndexMap<String, String> },
    /// Deletes the record the expression gives. It's kept in history, and a frozen record is never deleted (`0.2`).
    Delete(String),
}

#[derive(Debug, Default)]
pub enum Undo {
    #[default]
    Irreversible,
    Action { action: String, with: IndexMap<String, String> },
}

#[derive(Debug, Default)]
pub struct Security {
    pub read: Requirement,
    pub properties: IndexMap<String, Requirement>,
    pub links: IndexMap<String, Requirement>,
    pub functions: IndexMap<String, Requirement>,
    pub rules: IndexMap<String, Requirement>,
    pub raise: Vec<Raise>,
    pub actions: IndexMap<String, ActionSecurity>,
    pub releases: Vec<Release>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Requirement {
    pub level: String,
    pub compartments: BTreeSet<String>,
}

#[derive(Debug)]
pub enum Raise {
    When { when: String, to: String },
    From { link: String },
}

#[derive(Debug, Default)]
pub struct ActionSecurity {
    pub run: Requirement,
    pub eyes: Eyes,
}

#[derive(Debug)]
pub enum Eyes {
    Fixed(i64),
    ByLevel(IndexMap<String, i64>),
    /// Cases worked out on the full data, in order: the first whose `when` holds applies, and the last has no
    /// `when`. A case's own eyes are a number or a map by level, never more cases.
    When(Vec<EyesCase>),
}

#[derive(Debug)]
pub struct EyesCase {
    pub when: Option<String>,
    pub eyes: Eyes,
}

impl Eyes {
    /// The most any case asks for, for showing an action before its values are known. A map by level counts its
    /// highest entry.
    pub fn most(&self) -> i64 {
        match self {
            Eyes::Fixed(n) => *n,
            Eyes::ByLevel(map) => map.values().copied().max().unwrap_or(4),
            Eyes::When(cases) => cases.iter().map(|c| c.eyes.most()).max().unwrap_or(4),
        }
    }
}

impl Default for Eyes {
    fn default() -> Self {
        Eyes::Fixed(0)
    }
}

#[derive(Debug, Default)]
pub struct Release {
    pub to: String,
    pub fields: Vec<String>,
}

#[derive(Debug, Default)]
pub struct Test {
    pub question: String,
    pub uses: Vec<String>,
}

#[derive(Debug, Default, Clone)]
pub struct Bindings {
    pub sources: IndexMap<String, Source>,
    pub bindings: Vec<Binding>,
}

#[derive(Debug, Default, Clone)]
pub struct Source {
    pub connector: String,
    pub timezone: Option<String>,
    /// The lowest level anything read from this source may be kept at, from `security: { level }` (`0.2`).
    pub level: Option<String>,
}

#[derive(Debug, Default, Clone)]
pub struct Binding {
    pub object_type: String,
    pub from: Option<String>,
    pub source: Option<String>,
    /// For a binding whose `query` joins two or more sources, the sources it reads. Empty otherwise.
    pub sources: Vec<String>,
    pub query: Option<String>,
    pub source_key: Vec<String>,
    /// For a binding over several sources: the column holding each source's own key for the row, so each value can
    /// say which source row it came from.
    pub row_keys: IndexMap<String, String>,
    pub where_clause: Option<String>,
    pub priority: i64,
    pub authority: String,
    pub mode: String,
    pub columns: IndexMap<String, Column>,
    pub links: IndexMap<String, LinkBinding>,
    pub incremental: Option<Incremental>,
}

impl Binding {
    /// The sources the binding reads: its `sources`, or the one named by `source` or at the start of `from`.
    pub fn read_sources(&self) -> Vec<String> {
        if !self.sources.is_empty() {
            return self.sources.clone();
        }
        self.source.clone().or_else(|| self.from.as_deref().and_then(|f| f.split('.').next()).map(str::to_string)).into_iter().collect()
    }

    /// Whether the binding joins several sources in its query.
    pub fn joins_sources(&self) -> bool {
        self.sources.len() > 1
    }

    /// The name its records' IDs start with: its source, or for a binding over several, their names joined by `+`,
    /// such as `crm+billing`, so no one source's name claims them.
    pub fn record_source(&self) -> String {
        self.read_sources().join("+")
    }
}

/// Where one link of a binding comes from. Without `on`, its columns hold the target's `source_key` from the same
/// source. With `on`, its one column (or `sql`) holds a value, or a list of values, of the target's property `on`,
/// and the link goes to the record from any source whose property holds it.
#[derive(Debug, Default, Clone)]
pub struct LinkBinding {
    pub columns: Vec<String>,
    pub sql: Option<String>,
    pub on: Option<String>,
}

/// Reading only what changed since the last sync, by a column that grows whenever a row changes, with a full read
/// every `full_every` syncs so rows that went away are still noticed.
#[derive(Debug, Default, Clone)]
pub struct Incremental {
    pub column: String,
    pub full_every: i64,
}

#[derive(Debug, Default, Clone)]
pub struct Column {
    pub from: Option<String>,
    pub sql: Option<String>,
    pub map: IndexMap<String, String>,
    pub currency: Option<String>,
    pub currency_from: Option<String>,
    pub priority: Option<i64>,
    pub authority: Option<String>,
    /// In a binding over several sources, the one this value comes from.
    pub source: Option<String>,
}

#[derive(Debug, Default)]
pub struct Profile {
    pub connector: String,
    pub connector_type: String,
    pub level: String,
    /// The capabilities this system meets, so a pack that asks for one can use it (`meets`).
    pub meets: Vec<String>,
    pub operations: IndexMap<String, Operation>,
}

#[derive(Debug, Default, Clone)]
pub struct Operation {
    pub params: IndexMap<String, OperationParam>,
    pub returns: IndexMap<String, String>,
    pub idempotent: bool,
}

#[derive(Debug, Default, Clone)]
pub struct OperationParam {
    pub ty: String,
    pub required: bool,
}
