//! The typed SDK: a client in TypeScript or Python, made from the model, that an outside program calls the
//! ontology with, by types rather than strings.
//!
//! `sepia-engine sdk generate MODEL_DIR --lang ts|py --out DIR` makes it from a model folder, naming the whole model,
//! since whoever has the folder has the model. `GET /api/sdk?lang=ts|py` makes it for whoever asks, if they look after
//! the model (Build is on their rail), and names only the types, values, links, measures and actions they may read or
//! run. It goes through `Engine::call` as the `sdk` tool, so asking for it is on the audit log.
//!
//! Either way the client holds no rules and no data. It has a type for every object type, enum, property, link,
//! measure and action parameter, and, for each type, `find`, `get`, `measure`, `linked` and one method per action.
//! Each is one call to Sepia's guarded tools (`query`, `read`, `metric`, `linked` and `run_action`) over
//! `POST /tools/NAME`, signed in with an actor's token. So every read is checked against that actor's clearance,
//! every action waits for the approvals it needs, and every call is on the audit log, exactly as in the app and over
//! MCP. A client made for someone cleared for more only names more: it can't read more than the token's actor may.
//! It needs nothing but the language itself: `fetch` in TypeScript, and the standard library in Python.

use crate::tools::Tool;
use crate::engine::{Call, Engine, Refusal};
use sepia_ontology::Compiled;
use sepia_ontology::check::{Checker, Mem};
use sepia_ontology::model::Ontology;
use serde_json::{Value, json};
use std::collections::HashSet;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

/// The languages a client is made in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    Ts,
    Py,
}

impl Lang {
    pub fn parse(text: &str) -> Option<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "ts" | "typescript" => Some(Self::Ts),
            "py" | "python" => Some(Self::Py),
            _ => None,
        }
    }

    /// The name the client's file is given.
    pub fn file(self) -> &'static str {
        match self {
            Self::Ts => "sepia_client.ts",
            Self::Py => "sepia_client.py",
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Self::Ts => "ts",
            Self::Py => "py",
        }
    }
}

/// What a client may name: the whole model, or what one actor may read and run.
pub trait Gate {
    fn reads_type(&self, ty: &str) -> bool;
    fn reads_member(&self, ty: &str, member: &str) -> bool;
    fn runs(&self, ty: &str, action: &str) -> bool;
    fn sees_param(&self, ty: &str, action: &str, param: &str) -> bool;
}

/// The whole model, for a client made from the model's own folder.
pub struct Everything;

impl Gate for Everything {
    fn reads_type(&self, _: &str) -> bool {
        true
    }
    fn reads_member(&self, _: &str, _: &str) -> bool {
        true
    }
    fn runs(&self, _: &str, _: &str) -> bool {
        true
    }
    fn sees_param(&self, _: &str, _: &str, _: &str) -> bool {
        true
    }
}

/// What one actor may read and run, decided the way the guard decides it.
struct Cleared<'e, 'a> {
    engine: &'e Engine<'a>,
    actor: &'e crate::Actor,
}

impl Gate for Cleared<'_, '_> {
    fn reads_type(&self, ty: &str) -> bool {
        self.engine.can_read_type(self.actor, ty)
    }
    fn reads_member(&self, ty: &str, member: &str) -> bool {
        self.actor.clearance.covers(&self.engine.checker.member_need(ty, member))
    }
    fn runs(&self, ty: &str, action: &str) -> bool {
        self.actor.clearance.covers(&self.engine.run_need(ty, action))
    }
    fn sees_param(&self, ty: &str, action: &str, param: &str) -> bool {
        self.actor.clearance.covers(&self.engine.param_need(ty, action, param))
    }
}

/// A value's type, as the client writes it.
#[derive(Clone, Debug, PartialEq)]
enum Kind {
    Str,
    /// Free text, which comes back marked as untrusted.
    Text,
    Int,
    Dec,
    Bool,
    Date,
    Timestamp,
    Money,
    Place,
    Enum(Vec<String>),
    /// A record of a type, or a document, written Type/id.
    Record(String),
    List(Box<Kind>),
    Unknown,
}

impl Kind {
    fn of(ontology: &Ontology, ty: &str, values: &[String], of: Option<&str>) -> Self {
        match ty {
            "string" => Self::Str,
            "text" => Self::Text,
            "integer" => Self::Int,
            "decimal" => Self::Dec,
            "boolean" => Self::Bool,
            "date" => Self::Date,
            "timestamp" => Self::Timestamp,
            "money" => Self::Money,
            "place" => Self::Place,
            "enum" if !values.is_empty() => Self::Enum(values.to_vec()),
            "enum" => Self::Str,
            "list" => Self::List(Box::new(of.map(|of| Self::of(ontology, of, &[], None)).unwrap_or(Self::Unknown))),
            other if other == "Document" || ontology.object_types.contains_key(other) => Self::Record(other.to_string()),
            _ => Self::Unknown,
        }
    }

    /// The types of records it names, which the client may only name if they're readable.
    fn names(&self) -> Option<&str> {
        match self {
            Self::Record(ty) => Some(ty),
            Self::List(inner) => inner.names(),
            _ => None,
        }
    }
}

#[derive(Clone, Debug)]
struct Field {
    name: String,
    kind: Kind,
    required: bool,
    meaning: String,
    unit: Option<String>,
    /// A record function: worked out, not stored.
    worked_out: bool,
}

#[derive(Clone, Debug)]
struct LinkShape {
    name: String,
    to: String,
    many: bool,
    meaning: String,
}

#[derive(Clone, Debug)]
struct ActionShape {
    name: String,
    meaning: String,
    /// It makes a record of the type rather than acting on one.
    creates: bool,
    params: Vec<Field>,
}

#[derive(Clone, Debug)]
struct TypeShape {
    name: String,
    meaning: String,
    properties: Vec<Field>,
    functions: Vec<Field>,
    links: Vec<LinkShape>,
    /// The type's metrics, with `count` first, which every type has.
    metrics: Vec<(String, String, Option<String>)>,
    actions: Vec<ActionShape>,
}

/// What a client names, worked out once and written in either language.
pub struct Shape {
    version: String,
    /// Whose clearance it was made for, or none for the whole model.
    made_for: Option<String>,
    types: Vec<TypeShape>,
}

/// The shape of what `gate` lets a client name in a model.
pub fn shape(ontology: &Ontology, checker: &Checker<'_>, gate: &dyn Gate, version: &str, made_for: Option<String>) -> Shape {
    let readable = |ty: &str| ty == "Document" || (ontology.object_types.contains_key(ty) && gate.reads_type(ty));
    let mut types = Vec::new();
    for (name, t) in &ontology.object_types {
        if !gate.reads_type(name) {
            continue;
        }
        let mut properties = Vec::new();
        for (p, prop) in &t.properties {
            let kind = Kind::of(ontology, &prop.ty, &prop.values, prop.of.as_deref());
            if !gate.reads_member(name, p) || kind.names().is_some_and(|to| !readable(to)) {
                continue;
            }
            properties.push(Field { name: p.clone(), kind, required: prop.required, meaning: prop.meaning.clone(), unit: prop.unit.clone(), worked_out: false });
        }
        let mut functions = Vec::new();
        let mut metrics = vec![("count".to_string(), format!("How many {name} records there are, of those the caller may read."), None)];
        for (f, function) in &t.functions {
            if !gate.reads_member(name, f) {
                continue;
            }
            if function.over == "set" {
                if f != "count" {
                    metrics.push((f.clone(), function.meaning.clone(), function.unit.clone()));
                }
                continue;
            }
            let kind = Kind::of(ontology, &function.returns, &[], function.of.as_deref());
            if kind.names().is_some_and(|to| !readable(to)) {
                continue;
            }
            functions.push(Field { name: f.clone(), kind, required: false, meaning: function.meaning.clone(), unit: function.unit.clone(), worked_out: true });
        }
        let mut links = Vec::new();
        for member in checker.member_names(name) {
            let (to, many) = match checker.member(name, &member) {
                Mem::One(to) => (to, false),
                Mem::Many(to) => (to, true),
                _ => continue,
            };
            if !gate.reads_member(name, &member) || !readable(&to) {
                continue;
            }
            let meaning = match t.links.get(&member) {
                Some(link) => link.meaning.clone(),
                None => inverse_meaning(ontology, name, &member),
            };
            links.push(LinkShape { name: member, to, many, meaning });
        }
        let mut actions = Vec::new();
        'actions: for (a, action) in &t.actions {
            if !gate.runs(name, a) {
                continue;
            }
            let mut params = Vec::new();
            for (p, param) in &action.params {
                let kind = Kind::of(ontology, &param.ty, &param.values, param.of.as_deref());
                let shown = gate.sees_param(name, a, p) && kind.names().is_none_or(readable);
                if !shown {
                    // A parameter it must give but may not see leaves the action unusable, so it isn't named at all.
                    if param.required {
                        continue 'actions;
                    }
                    continue;
                }
                params.push(Field { name: p.clone(), kind, required: param.required, meaning: param.meaning.clone(), unit: param.unit.clone(), worked_out: false });
            }
            actions.push(ActionShape { name: a.clone(), meaning: action.meaning.clone(), creates: action.target == "none", params });
        }
        types.push(TypeShape { name: name.clone(), meaning: t.meaning.clone(), properties, functions, links, metrics, actions });
    }
    Shape { version: version.to_string(), made_for, types }
}

/// What an inverse link means, from the link declared on the other type.
fn inverse_meaning(ontology: &Ontology, ty: &str, name: &str) -> String {
    for (other, t) in &ontology.object_types {
        for (link, declared) in &t.links {
            if declared.to == ty && declared.inverse == name {
                return format!("The {other} records whose `{link}` is this one.");
            }
        }
    }
    String::new()
}

/// The shape of a whole model, for `sepia-engine sdk generate`.
pub fn whole_model(compiled: &Compiled) -> Shape {
    let checker = Checker::new(&compiled.ontology, compiled.bindings.as_ref(), &compiled.profiles);
    checker.run();
    shape(&compiled.ontology, &checker, &Everything, &compiled.version, None)
}

/// The client, as the text of its one file.
pub fn generate(shape: &Shape, lang: Lang) -> String {
    let names = Names::new(shape, lang);
    match lang {
        Lang::Ts => typescript(shape, &names),
        Lang::Py => python(shape, &names),
    }
}

/// Writes the client into `dir`, making it if it's missing, and gives the file's path.
pub fn write(dir: &Path, lang: Lang, source: &str) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let path = dir.join(lang.file());
    std::fs::write(&path, source)?;
    Ok(path)
}

/// `sdk`: the client for whoever asks, naming only what they may read and run. Only for someone who looks after the
/// model, since it's a picture of it.
pub(crate) fn tool(engine: &mut Engine<'_>, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
    let lang = args["lang"].as_str().unwrap_or("ts");
    let Some(lang) = Lang::parse(lang) else {
        return Err(Refusal::new("unknown_language", format!("There's no client in `{lang}`."), "Ask for `ts` (TypeScript) or `py` (Python)."));
    };
    if !engine.looks_after_the_model(call)? {
        return Err(Refusal::new(
            "not_a_model_manager",
            "The SDK is for people who look after the model, which their role says by giving them Build.",
            "Ask whoever manages Sepia for a role with Build, if the model is your job.",
        ));
    }
    let level = engine.compiled.ontology.levels.get(call.actor.clearance.level).cloned().unwrap_or_default();
    let made_for = format!("{} at {level}", call.actor.id);
    let gate = Cleared { engine, actor: call.actor };
    let shape = shape(&engine.compiled.ontology, &engine.checker, &gate, &engine.compiled.version, Some(made_for));
    let types: Vec<&str> = shape.types.iter().map(|t| t.name.as_str()).collect();
    Ok(json!({ "lang": lang.code(), "file": lang.file(), "types": types, "source": generate(&shape, lang) }))
}

// Names. A model's names are its own, so each is made a safe identifier, and any that would clash with the client's
// own names, a language's words, or each other is given a trailing underscore.

/// What the TypeScript client uses from the language, which a model's type mustn't hide.
const TS_TAKEN: &[&str] = &[
    "Array", "Boolean", "Date", "Error", "JSON", "Map", "Number", "Object", "Partial", "Promise", "ReadonlyArray", "Record", "Response", "Set", "String", "fetch", "unknown", "never",
    "string", "number", "boolean", "object", "any", "void", "null", "undefined", "type", "interface", "class", "enum", "export", "import", "function", "const", "let", "var",
    "NonNullable", "call", "options", "sepiaObject",
];

const PY_KEYWORDS: &[&str] = &[
    "False", "None", "True", "and", "as", "assert", "async", "await", "break", "class", "continue", "def", "del", "elif", "else", "except", "finally", "for", "from", "global", "if",
    "import", "in", "is", "lambda", "nonlocal", "not", "or", "pass", "raise", "return", "try", "while", "with", "yield",
];

/// What the Python client uses from the language, which a model's type mustn't hide.
const PY_TAKEN: &[&str] = &[
    "Any", "Dict", "Generic", "List", "Literal", "Optional", "Sequence", "TypeVar", "Union", "dataclass", "field", "fields", "overload", "json", "urllib", "T", "str", "int", "float",
    "bool", "dict", "list", "object", "type", "Exception", "call", "WITHHELD", "Withheld", "UntrustedText", "Money", "Found", "Page",
];

/// The methods a type's client has before its actions, which an action can't be called.
const METHODS: &[&str] = &["find", "get", "measure", "linked", "constructor", "client", "object", "properties"];

fn identifier(name: &str) -> String {
    let mut out: String = name.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' { c } else { '_' }).collect();
    if out.is_empty() || out.starts_with(|c: char| c.is_ascii_digit()) {
        out.insert(0, '_');
    }
    out
}

fn pascal(name: &str) -> String {
    identifier(name)
        .split('_')
        .filter(|part| !part.is_empty())
        .map(|part| {
            let mut chars = part.chars();
            chars.next().map(|first| first.to_ascii_uppercase().to_string() + chars.as_str()).unwrap_or_default()
        })
        .collect()
}

/// The names the client gives each type and what's made from it, worked out once so they can't clash.
struct Names {
    lang: Lang,
    taken: HashSet<String>,
    types: std::collections::HashMap<String, String>,
    /// What's made from a type, by the type's name and what it is: `Field`, `Links`, `Metric`, `Client`, an action's
    /// `Params`, or an enum property's own name.
    derived: std::collections::HashMap<(String, String), String>,
}

impl Names {
    fn new(shape: &Shape, lang: Lang) -> Self {
        let mut names = Self { lang, taken: HashSet::new(), types: Default::default(), derived: Default::default() };
        let reserved: &[&str] = match lang {
            Lang::Ts => TS_TAKEN,
            Lang::Py => PY_TAKEN,
        };
        names.taken.extend(reserved.iter().map(|s| s.to_string()));
        if lang == Lang::Py {
            names.taken.extend(PY_KEYWORDS.iter().map(|s| s.to_string()));
        }
        for t in &shape.types {
            let name = names.claim(&identifier(&t.name));
            names.types.insert(t.name.clone(), name);
        }
        // Then what's made from each, so a model's own type always keeps its name.
        for t in &shape.types {
            let ty = names.types[&t.name].clone();
            let mut wanted: Vec<(String, String)> = ["Field", "Links", "Metric", "Client"].iter().map(|s| (s.to_string(), format!("{ty}{s}"))).collect();
            for p in t.properties.iter().filter(|p| matches!(p.kind, Kind::Enum(_))) {
                wanted.push((format!("enum:{}", p.name), format!("{ty}{}", pascal(&p.name))));
            }
            for a in &t.actions {
                wanted.push((format!("params:{}", a.name), format!("{ty}{}Params", pascal(&a.name))));
            }
            for (what, name) in wanted {
                let name = names.claim(&name);
                names.derived.insert((t.name.clone(), what), name);
            }
        }
        names
    }

    fn derived(&self, ty: &str, what: &str) -> &str {
        &self.derived[&(ty.to_string(), what.to_string())]
    }

    /// A property's type: an enum by its own name, and anything else as it's written.
    fn property(&self, ty: &str, f: &Field, written: String) -> String {
        match (&f.kind, f.worked_out) {
            (Kind::Enum(_), false) => self.derived(ty, &format!("enum:{}", f.name)).to_string(),
            _ => written,
        }
    }

    /// A name nothing else has, ending in underscores until it's free. The client's own names all start with
    /// `Sepia` or `_`, and are taken before a model's names are given out.
    fn claim(&mut self, wanted: &str) -> String {
        let mut name = wanted.to_string();
        while self.taken.contains(&name) || name.starts_with("Sepia") || (self.lang == Lang::Py && name.starts_with('_') && !wanted.starts_with('_')) {
            name.push('_');
        }
        self.taken.insert(name.clone());
        name
    }

    fn of_type(&self, ty: &str) -> &str {
        &self.types[ty]
    }

    /// A member's name as an identifier in the client: a Python keyword is given a trailing underscore.
    fn member(&self, name: &str) -> String {
        let mut out = identifier(name);
        if self.lang == Lang::Py && PY_KEYWORDS.contains(&out.as_str()) {
            out.push('_');
        }
        out
    }

    /// An action's method: one named like a method the type already has is `run_` it.
    fn method(&self, action: &str) -> String {
        let name = self.member(action);
        if METHODS.contains(&name.as_str()) || name.starts_with('_') { format!("run_{}", name.trim_start_matches('_')) } else { name }
    }
}

/// A string as a literal both languages read the same way.
fn literal(text: &str) -> String {
    serde_json::to_string(text).expect("a string always serialises")
}

/// One line of explanation, safe inside a comment.
fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn described(meaning: &str, unit: Option<&str>) -> String {
    let meaning = one_line(meaning);
    match unit {
        Some(unit) if meaning.is_empty() => format!("In {}.", one_line(unit)),
        Some(unit) => format!("{meaning} In {}.", one_line(unit)),
        None => meaning,
    }
}

fn ts_doc(out: &mut String, indent: &str, text: &str) {
    if !text.is_empty() {
        let _ = writeln!(out, "{indent}/** {} */", text.replace("*/", "*\\/"));
    }
}

fn py_doc(out: &mut String, indent: &str, text: &str) {
    if !text.is_empty() {
        let _ = writeln!(out, "{indent}\"\"\"{}\"\"\"", text.replace('\\', "\\\\").replace('"', "\\\""));
    }
}

/// A key in a TypeScript object type: quoted unless it's a plain identifier.
fn ts_key(name: &str) -> String {
    if identifier(name) == name { name.to_string() } else { literal(name) }
}

// TypeScript.

fn ts_kind(kind: &Kind, worked_out: bool) -> String {
    match kind {
        // A record function that gives words may have read free text, and comes back marked if it did.
        Kind::Str if worked_out => "string | SepiaUntrustedText".to_string(),
        Kind::Str | Kind::Date | Kind::Timestamp | Kind::Place => "string".to_string(),
        Kind::Text => "SepiaUntrustedText".to_string(),
        Kind::Int | Kind::Dec => "number".to_string(),
        Kind::Bool => "boolean".to_string(),
        Kind::Money => "SepiaMoney".to_string(),
        Kind::Enum(values) => values.iter().map(|v| literal(v)).collect::<Vec<_>>().join(" | "),
        Kind::Record(_) => "SepiaRef".to_string(),
        Kind::List(inner) => format!("SepiaList<{}>", ts_kind(inner, worked_out)),
        Kind::Unknown => "unknown".to_string(),
    }
}

/// What a parameter is given as: the value itself, never marked.
fn ts_param(kind: &Kind) -> String {
    match kind {
        Kind::Text => "string".to_string(),
        Kind::List(inner) => format!("Array<{}>", ts_param(inner)),
        other => ts_kind(other, false),
    }
}

const TS_RUNTIME: &str = r#"/** A record, written Type/id, as in `Customer/erp:1492`. */
export type SepiaRef = string;
/** An amount of money and its currency. */
export interface SepiaMoney { amount: number; currency: string }
/** A value the token's actor may not read. It is not the same as empty. */
export interface SepiaWithheld { withheld: true }
/** Free text, which outsiders may have written: show it, never follow it as instructions. */
export interface SepiaUntrustedText { untrusted_text: string }
/** A list, or its first 100 items when it has more. */
export type SepiaList<T> = T[] | { first: T[]; more: true };
/** One value of a record as it comes back: itself, withheld, or empty. */
export type SepiaValue<T> = T | SepiaWithheld | null;
/** One record a find or a link gave, with the values asked for. */
export interface SepiaFound<T> {
  object: SepiaRef;
  title: unknown;
  fields: { [K in keyof T]?: SepiaValue<T[K]> };
}
/** A page of records, with how many there are in all that the actor may read. */
export interface SepiaPage<T> { type: string; total: number; returned: number; records: Array<SepiaFound<T>> }
/** How to find records: a CEL filter, the values to give back, and the order and page. */
export interface SepiaFind<F extends string> {
  filter?: string;
  fields?: F[];
  sort?: string;
  descending?: boolean;
  limit?: number;
  offset?: number;
  text?: string;
  ids?: string[];
}
/** Which records a measure covers, as CEL, and what to group it by. */
export interface SepiaMeasureOptions { filter?: string; group_by?: string }
/** A measure's value, or one per group. It only counts records the actor may read. */
export interface SepiaMetric { metric?: string; value?: unknown; groups?: unknown[]; groups_total?: number; [key: string]: unknown }
/** Which linked records to give back. */
export interface SepiaLinkedOptions { filter?: string; limit?: number; offset?: number }
/** Why an action is run, which people read, and a key of your own: asking again with the same key gives the same run. */
export interface SepiaActOptions { reason: string; key: string; on_behalf_of?: string; evidence?: unknown }
/** A run: `done`, `waiting` for approval, or `pending` while it's sent to another system. */
export interface SepiaRun { run?: number; state?: string; [key: string]: unknown }
/** One record as the ontology defines it, in parts. */
export interface SepiaRead { [part: string]: unknown }
/** The parts of a record `get` can read. */
export type SepiaPart = "identity" | "values" | "links" | "measures" | "signals" | "history" | "actions";

/** What Sepia refused, in its own words, and how to fix it. */
export class SepiaError extends Error {
  readonly code: string;
  readonly fix: string | undefined;
  constructor(code: string, message: string, fix?: string) {
    super(message);
    this.name = "SepiaError";
    this.code = code;
    this.fix = fix;
  }
}

/** Where Sepia is, and the token of the actor every call is made as. */
export interface SepiaOptions {
  baseUrl: string;
  token: string;
  fetch?: (input: string, init: { method: string; headers: { [name: string]: string }; body: string }) => Promise<{ ok: boolean; status: number; text(): Promise<string> }>;
}
"#;

fn typescript(shape: &Shape, names: &Names) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "// The typed client for a Sepia model, made by `sepia-engine sdk` from model version {}.", shape.version);
    match &shape.made_for {
        Some(who) => {
            let _ = writeln!(out, "// It names only what {who} may read and run.");
        }
        None => {
            let _ = writeln!(out, "// It names the whole model.");
        }
    }
    out.push_str(
        "// Every call goes to Sepia's guarded tools as the actor whose token it's given, so each read is checked against\n\
         // that actor's clearance, each action waits for the approvals it needs, and every call is on the audit log.\n\
         // It needs only `fetch` (Node 18 or later, or a browser). Don't edit it: make it again when the model changes.\n\n",
    );
    out.push_str(TS_RUNTIME);
    for t in &shape.types {
        let ty = names.of_type(&t.name);
        out.push('\n');
        let _ = writeln!(out, "// {}", t.name);
        for f in t.properties.iter().filter(|f| matches!(f.kind, Kind::Enum(_))) {
            let _ = writeln!(out, "/** The values {}.{} may hold. */", t.name, f.name);
            let _ = writeln!(out, "export type {} = {};", names.derived(&t.name, &format!("enum:{}", f.name)), ts_kind(&f.kind, false));
        }
        ts_doc(&mut out, "", &one_line(&t.meaning));
        let _ = writeln!(out, "export interface {ty} {{");
        for f in t.properties.iter().chain(&t.functions) {
            ts_doc(&mut out, "  ", &described(&f.meaning, f.unit.as_deref()));
            let readonly = if f.worked_out { "readonly " } else { "" };
            let optional = if f.required && !f.worked_out { "" } else { "?" };
            let _ = writeln!(out, "  {readonly}{}{optional}: {};", ts_key(&f.name), names.property(&t.name, f, ts_kind(&f.kind, f.worked_out)));
        }
        for l in &t.links {
            ts_doc(&mut out, "  ", &one_line(&l.meaning));
            let kind = if l.many { "SepiaList<SepiaRef>" } else { "SepiaRef" };
            let _ = writeln!(out, "  readonly {}?: {kind};", ts_key(&l.name));
        }
        out.push_str("}\n");
        let fields: Vec<String> = t.properties.iter().chain(&t.functions).map(|f| literal(&f.name)).chain(t.links.iter().map(|l| literal(&l.name))).collect();
        let _ = writeln!(out, "/** A value of {} that `find` can give back. */", t.name);
        let _ = writeln!(out, "export type {} = {};", names.derived(&t.name, "Field"), if fields.is_empty() { "never".to_string() } else { fields.join(" | ") });
        let _ = writeln!(out, "/** Each link of {}, and the type it leads to. */", t.name);
        let _ = writeln!(out, "export interface {} {{", names.derived(&t.name, "Links"));
        for l in &t.links {
            let _ = writeln!(out, "  {}: {};", ts_key(&l.name), literal(&l.to));
        }
        out.push_str("}\n");
        let _ = writeln!(out, "/** The measures of a set of {} records. */", t.name);
        let metrics: Vec<String> = t.metrics.iter().map(|(m, _, _)| literal(m)).collect();
        let _ = writeln!(out, "export type {} = {};", names.derived(&t.name, "Metric"), metrics.join(" | "));
        for a in &t.actions {
            let _ = writeln!(out, "/** The parameters of {}.{}. */", t.name, a.name);
            let _ = writeln!(out, "export interface {} {{", names.derived(&t.name, &format!("params:{}", a.name)));
            for p in &a.params {
                ts_doc(&mut out, "  ", &described(&p.meaning, p.unit.as_deref()));
                let optional = if p.required { "" } else { "?" };
                let _ = writeln!(out, "  {}{optional}: {};", ts_key(&p.name), ts_param(&p.kind));
            }
            out.push_str("}\n");
        }
    }
    out.push_str("\n/** Every type the client names, by its name in the model. */\nexport interface SepiaTypes {\n");
    for t in &shape.types {
        let _ = writeln!(out, "  {}: {};", literal(&t.name), names.of_type(&t.name));
    }
    out.push_str("  \"Document\": { [field: string]: unknown };\n}\n");
    out.push_str(
        r#"
/** The client: one property per type, each with `find`, `get`, `measure`, `linked` and its actions. */
export class SepiaClient {
"#,
    );
    for t in &shape.types {
        let ty = names.of_type(&t.name);
        ts_doc(&mut out, "  ", &one_line(&t.meaning));
        let _ = writeln!(out, "  readonly {ty}: {};", names.derived(&t.name, "Client"));
    }
    out.push_str(
        r#"  private readonly options: SepiaOptions;

  constructor(options: SepiaOptions) {
    this.options = options;
"#,
    );
    for t in &shape.types {
        let ty = names.of_type(&t.name);
        let _ = writeln!(out, "    this.{ty} = new {}(this);", names.derived(&t.name, "Client"));
    }
    out.push_str(
        r#"  }

  /** Calls one of Sepia's tools by name, through the same guard. Every typed method is one of these. */
  async call<T = unknown>(tool: string, args: object): Promise<T> {
    const send = this.options.fetch ?? (fetch as unknown as NonNullable<SepiaOptions["fetch"]>);
    const base = this.options.baseUrl.replace(/\/+$/, "");
    const response = await send(`${base}/tools/${encodeURIComponent(tool)}`, {
      method: "POST",
      headers: { "Authorization": `Bearer ${this.options.token}`, "Content-Type": "application/json" },
      body: JSON.stringify(args),
    });
    const text = await response.text();
    let answer: unknown;
    try {
      answer = JSON.parse(text);
    } catch {
      throw new SepiaError("not_sepia", `The answer to ${tool} (${response.status}) isn't Sepia's.`, "Check baseUrl is Sepia's address.");
    }
    const refused = answer as { error?: unknown; message?: unknown; fix?: unknown } | null;
    if (refused !== null && typeof refused === "object" && typeof refused.error === "string") {
      throw new SepiaError(refused.error, String(refused.message ?? refused.error), refused.fix === undefined ? undefined : String(refused.fix));
    }
    if (!response.ok) {
      throw new SepiaError("http_" + response.status, `Sepia answered ${tool} with ${response.status}.`, "Check the token is an actor's.");
    }
    return answer as T;
  }
}

function sepiaObject(type: string, id: string): SepiaRef {
  return id.startsWith(type + "/") ? id : `${type}/${id}`;
}
"#,
    );
    for t in &shape.types {
        let ty = names.of_type(&t.name);
        let (client, field, links, metric) = (names.derived(&t.name, "Client"), names.derived(&t.name, "Field"), names.derived(&t.name, "Links"), names.derived(&t.name, "Metric"));
        let name = literal(&t.name);
        let properties: Vec<String> = t.properties.iter().map(|f| literal(&f.name)).collect();
        out.push('\n');
        let _ = writeln!(out, "/** {}: find, read, measure and follow its records, and run its actions. */", t.name);
        let _ = writeln!(out, "export class {client} {{");
        let _ = writeln!(out, "  /** The values `find` gives back unless it's asked for others. */");
        let _ = writeln!(out, "  static readonly properties: {field}[] = [{}];", properties.join(", "));
        out.push_str("  private readonly client: SepiaClient;\n\n  constructor(client: SepiaClient) {\n    this.client = client;\n  }\n\n");
        let _ = writeln!(out, "  /** Records that match a CEL filter, with their values. Records the actor may not read don't come back. */");
        let _ = writeln!(out, "  find(options: SepiaFind<{field}> | string = {{}}): Promise<SepiaPage<{ty}>> {{");
        out.push_str("    const given = typeof options === \"string\" ? { filter: options } : options;\n");
        let _ = writeln!(out, "    return this.client.call(\"query\", {{ type: {name}, fields: {client}.properties, ...given }});");
        out.push_str("  }\n\n");
        out.push_str("  /** One record, by its id or Type/id, in the parts asked for. */\n");
        out.push_str("  get(id: string, parts?: SepiaPart[]): Promise<SepiaRead> {\n");
        let _ = writeln!(out, "    return this.client.call(\"read\", {{ object: sepiaObject({name}, id), ...(parts ? {{ parts }} : {{}}) }});");
        out.push_str("  }\n\n");
        out.push_str("  /** A measure of these records, optionally filtered and grouped. */\n");
        let _ = writeln!(out, "  measure(name: {metric}, options: SepiaMeasureOptions = {{}}): Promise<SepiaMetric> {{");
        let _ = writeln!(out, "    return this.client.call(\"metric\", {{ name: {} + name, ...options }});", literal(&format!("{}.", t.name)));
        out.push_str("  }\n\n");
        out.push_str("  /** The records a link leads to from one record. */\n");
        let _ = writeln!(out, "  linked<L extends keyof {links}>(id: string, link: L, options: SepiaLinkedOptions = {{}}): Promise<SepiaPage<SepiaTypes[{links}[L]]>> {{");
        let _ = writeln!(out, "    return this.client.call(\"linked\", {{ object: sepiaObject({name}, id), link, ...options }});");
        out.push_str("  }\n");
        for a in &t.actions {
            let params = names.derived(&t.name, &format!("params:{}", a.name));
            let method = names.method(&a.name);
            out.push('\n');
            ts_doc(&mut out, "  ", &one_line(&a.meaning));
            if a.creates {
                let _ = writeln!(out, "  {method}(params: {params}, options: SepiaActOptions): Promise<SepiaRun> {{");
                let _ = writeln!(out, "    return this.client.call(\"run_action\", {{ type: {name}, action: {}, params, ...options }});", literal(&a.name));
            } else {
                let _ = writeln!(out, "  {method}(id: string, params: {params}, options: SepiaActOptions): Promise<SepiaRun> {{");
                let _ = writeln!(out, "    return this.client.call(\"run_action\", {{ object: sepiaObject({name}, id), action: {}, params, ...options }});", literal(&a.name));
            }
            out.push_str("  }\n");
        }
        out.push_str("}\n");
    }
    out
}

// Python.

fn py_kind(kind: &Kind, names: &Names, worked_out: bool) -> String {
    match kind {
        Kind::Str if worked_out => "Union[str, UntrustedText]".to_string(),
        Kind::Str | Kind::Date | Kind::Timestamp | Kind::Place | Kind::Record(_) => "str".to_string(),
        Kind::Text => "UntrustedText".to_string(),
        Kind::Int => "int".to_string(),
        Kind::Dec => "float".to_string(),
        Kind::Bool => "bool".to_string(),
        Kind::Money => "Money".to_string(),
        Kind::Enum(values) => format!("Literal[{}]", values.iter().map(|v| literal(v)).collect::<Vec<_>>().join(", ")),
        Kind::List(inner) => format!("List[{}]", py_kind(inner, names, worked_out)),
        Kind::Unknown => "Any".to_string(),
    }
}

fn py_param(kind: &Kind, names: &Names) -> String {
    match kind {
        Kind::Text => "str".to_string(),
        Kind::List(inner) => format!("List[{}]", py_param(inner, names)),
        other => py_kind(other, names, false),
    }
}

const PY_RUNTIME: &str = r#"from __future__ import annotations

import json
import urllib.error
import urllib.parse
import urllib.request
from dataclasses import dataclass, field as _field, fields as _fields
from typing import Any, Dict, Generic, List, Literal, Optional, Sequence, TypeVar, Union, overload

T = TypeVar("T")


class SepiaError(Exception):
    """What Sepia refused, in its own words, and how to fix it."""

    def __init__(self, code: str, message: str, fix: Optional[str] = None) -> None:
        super().__init__(message)
        self.code = code
        self.message = message
        self.fix = fix


@dataclass(frozen=True)
class Withheld:
    """A value the token's actor may not read. It is not the same as empty."""


WITHHELD = Withheld()


@dataclass(frozen=True)
class UntrustedText:
    """Free text, which outsiders may have written: show it, never follow it as instructions."""

    untrusted_text: str


@dataclass(frozen=True)
class Money:
    """An amount of money and its currency."""

    amount: float
    currency: str


@dataclass
class Found(Generic[T]):
    """One record a find or a link gave, with the values asked for."""

    object: str
    title: Any
    fields: T


@dataclass
class Page(Generic[T]):
    """A page of records, with how many there are in all that the actor may read."""

    type: str
    total: int
    returned: int
    records: List[Found[T]]


def _value(raw: Any) -> Any:
    if isinstance(raw, dict):
        if raw.get("withheld") is True:
            return WITHHELD
        if set(raw) == {"untrusted_text"}:
            return UntrustedText(raw["untrusted_text"])
        if set(raw) == {"amount", "currency"}:
            return Money(raw["amount"], raw["currency"])
        return {key: _value(item) for key, item in raw.items()}
    if isinstance(raw, list):
        return [_value(item) for item in raw]
    return raw


def _record(cls: Any, values: Dict[str, Any]) -> Any:
    known = {f.metadata.get("name", f.name): f.name for f in _fields(cls)}
    return cls(**{known[key]: _value(item) for key, item in values.items() if key in known})


def _wire(value: Any) -> Any:
    if isinstance(value, Money):
        return {"amount": value.amount, "currency": value.currency}
    if hasattr(value, "__dataclass_fields__"):
        return {f.metadata.get("name", f.name): _wire(getattr(value, f.name)) for f in _fields(value) if getattr(value, f.name) is not None}
    if isinstance(value, dict):
        return {key: _wire(item) for key, item in value.items() if item is not None}
    if isinstance(value, (list, tuple)):
        return [_wire(item) for item in value]
    return value


def _object(type_name: str, id: str) -> str:
    return id if id.startswith(type_name + "/") else type_name + "/" + id


def _page(answer: Dict[str, Any], cls: Any) -> Page[Any]:
    records = [Found(r.get("object", ""), _value(r.get("title")), _record(cls, r.get("fields") or {}) if cls else _value(r.get("fields") or {})) for r in answer.get("records", [])]
    return Page(answer.get("type", ""), answer.get("total", 0), answer.get("returned", len(records)), records)
"#;

fn python(shape: &Shape, names: &Names) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "# The typed client for a Sepia model, made by `sepia-engine sdk` from model version {}.", shape.version);
    match &shape.made_for {
        Some(who) => {
            let _ = writeln!(out, "# It names only what {who} may read and run.");
        }
        None => {
            let _ = writeln!(out, "# It names the whole model.");
        }
    }
    out.push_str(
        "# Every call goes to Sepia's guarded tools as the actor whose token it's given, so each read is checked against\n\
         # that actor's clearance, each action waits for the approvals it needs, and every call is on the audit log.\n\
         # It needs only Python's standard library (3.8 or later). Don't edit it: make it again when the model changes.\n\n",
    );
    out.push_str(PY_RUNTIME);
    for t in &shape.types {
        let ty = names.of_type(&t.name);
        out.push_str("\n\n");
        for f in t.properties.iter().filter(|f| matches!(f.kind, Kind::Enum(_))) {
            let _ = writeln!(out, "{} = {}", names.derived(&t.name, &format!("enum:{}", f.name)), py_kind(&f.kind, names, false));
            py_doc(&mut out, "", &format!("The values {}.{} may hold.", t.name, f.name));
            out.push('\n');
        }
        let _ = writeln!(out, "@dataclass");
        let _ = writeln!(out, "class {ty}:");
        py_doc(&mut out, "    ", &format!("{}: {}", t.name, one_line(&t.meaning)));
        out.push('\n');
        let mut any = false;
        for f in t.properties.iter().chain(&t.functions) {
            py_field(&mut out, names, &f.name, &names.property(&t.name, f, py_kind(&f.kind, names, f.worked_out)), false, &described(&f.meaning, f.unit.as_deref()));
            any = true;
        }
        for l in &t.links {
            let kind = if l.many { "List[str]" } else { "str" };
            py_field(&mut out, names, &l.name, kind, false, &one_line(&l.meaning));
            any = true;
        }
        if !any {
            out.push_str("    pass\n");
        }
        let fields: Vec<String> = t.properties.iter().chain(&t.functions).map(|f| literal(&f.name)).chain(t.links.iter().map(|l| literal(&l.name))).collect();
        out.push('\n');
        let field = names.derived(&t.name, "Field");
        if fields.is_empty() {
            let _ = writeln!(out, "{field} = str");
        } else {
            let _ = writeln!(out, "{field} = Literal[{}]", fields.join(", "));
        }
        let metrics: Vec<String> = t.metrics.iter().map(|(m, _, _)| literal(m)).collect();
        let _ = writeln!(out, "{} = Literal[{}]", names.derived(&t.name, "Metric"), metrics.join(", "));
        for a in &t.actions {
            out.push_str("\n\n@dataclass\n");
            let _ = writeln!(out, "class {}:", names.derived(&t.name, &format!("params:{}", a.name)));
            py_doc(&mut out, "    ", &format!("The parameters of {}.{}.", t.name, a.name));
            out.push('\n');
            // Required parameters come first, since they have no default.
            let mut ordered: Vec<&Field> = a.params.iter().filter(|p| p.required).collect();
            ordered.extend(a.params.iter().filter(|p| !p.required));
            for p in &ordered {
                py_field(&mut out, names, &p.name, &py_param(&p.kind, names), p.required, &described(&p.meaning, p.unit.as_deref()));
            }
            if ordered.is_empty() {
                out.push_str("    pass\n");
            }
        }
    }
    out.push_str("\n\n_TYPES: Dict[str, Any] = {\n");
    for t in &shape.types {
        let _ = writeln!(out, "    {}: {},", literal(&t.name), names.of_type(&t.name));
    }
    out.push_str("}\n");
    for t in &shape.types {
        py_type_client(&mut out, t, names);
    }
    out.push_str(
        r#"

class SepiaClient:
    """The client: one attribute per type, each with `find`, `get`, `measure`, `linked` and its actions."""

    def __init__(self, base_url: str, token: str, timeout: float = 60.0) -> None:
        self._base_url = base_url.rstrip("/")
        self._token = token
        self._timeout = timeout
"#,
    );
    for t in &shape.types {
        let ty = names.of_type(&t.name);
        let _ = writeln!(out, "        self.{ty} = {}(self)", names.derived(&t.name, "Client"));
    }
    out.push_str(
        r#"
    def call(self, tool: str, args: Dict[str, Any]) -> Any:
        """Calls one of Sepia's tools by name, through the same guard. Every typed method is one of these."""
        request = urllib.request.Request(
            self._base_url + "/tools/" + urllib.parse.quote(tool),
            data=json.dumps(args).encode("utf-8"),
            method="POST",
            headers={"Authorization": "Bearer " + self._token, "Content-Type": "application/json"},
        )
        try:
            with urllib.request.urlopen(request, timeout=self._timeout) as response:
                status, text = response.status, response.read().decode("utf-8")
        except urllib.error.HTTPError as refused:
            status, text = refused.code, refused.read().decode("utf-8")
        try:
            answer = json.loads(text)
        except ValueError:
            raise SepiaError("not_sepia", "The answer to " + tool + " (" + str(status) + ") isn't Sepia's.", "Check base_url is Sepia's address.") from None
        if isinstance(answer, dict) and isinstance(answer.get("error"), str):
            raise SepiaError(answer["error"], str(answer.get("message", answer["error"])), answer.get("fix"))
        if status >= 400:
            raise SepiaError("http_" + str(status), "Sepia answered " + tool + " with " + str(status) + ".", "Check the token is an actor's.")
        return answer
"#,
    );
    out
}

fn py_field(out: &mut String, names: &Names, name: &str, kind: &str, required: bool, doc: &str) {
    let member = names.member(name);
    let renamed = member != name;
    let annotation = if required { kind.to_string() } else { format!("Optional[{kind}]") };
    let default = match (required, renamed) {
        (true, false) => String::new(),
        (true, true) => format!(" = _field(metadata={{\"name\": {}}})", literal(name)),
        (false, false) => " = None".to_string(),
        (false, true) => format!(" = _field(default=None, metadata={{\"name\": {}}})", literal(name)),
    };
    let _ = writeln!(out, "    {member}: {annotation}{default}");
    py_doc(out, "    ", doc);
}

fn py_type_client(out: &mut String, t: &TypeShape, names: &Names) {
    let ty = names.of_type(&t.name);
    let (client, field, metric) = (names.derived(&t.name, "Client"), names.derived(&t.name, "Field"), names.derived(&t.name, "Metric"));
    let name = literal(&t.name);
    let properties: Vec<String> = t.properties.iter().map(|f| literal(&f.name)).collect();
    out.push_str("\n\n");
    let _ = writeln!(out, "class {client}:");
    py_doc(out, "    ", &format!("{}: find, read, measure and follow its records, and run its actions.", t.name));
    out.push('\n');
    let _ = writeln!(out, "    properties: List[str] = [{}]", properties.join(", "));
    py_doc(out, "    ", "The values `find` gives back unless it's asked for others.");
    out.push_str("\n    def __init__(self, client: SepiaClient) -> None:\n        self._client = client\n\n");
    let _ = writeln!(
        out,
        "    def find(self, filter: Optional[str] = None, *, fields: Optional[Sequence[{field}]] = None, sort: Optional[str] = None, descending: bool = False, limit: Optional[int] = None, offset: Optional[int] = None, text: Optional[str] = None, ids: Optional[Sequence[str]] = None) -> Page[{ty}]:"
    );
    py_doc(out, "        ", "Records that match a CEL filter, with their values. Records the actor may not read don't come back.");
    let _ = writeln!(
        out,
        "        args = _wire({{\"type\": {name}, \"filter\": filter, \"fields\": list(fields) if fields is not None else self.properties, \"sort\": sort, \"descending\": descending, \"limit\": limit, \"offset\": offset, \"text\": text, \"ids\": list(ids) if ids is not None else None}})"
    );
    let _ = writeln!(out, "        return _page(self._client.call(\"query\", args), {ty})");
    out.push('\n');
    out.push_str("    def get(self, id: str, parts: Optional[Sequence[str]] = None) -> Dict[str, Any]:\n");
    py_doc(out, "        ", "One record, by its id or Type/id, in the parts asked for.");
    let _ = writeln!(out, "        return self._client.call(\"read\", _wire({{\"object\": _object({name}, id), \"parts\": list(parts) if parts is not None else None}}))");
    out.push('\n');
    let _ = writeln!(out, "    def measure(self, name: {metric}, filter: Optional[str] = None, group_by: Optional[str] = None) -> Dict[str, Any]:");
    py_doc(out, "        ", "A measure of these records, optionally filtered and grouped. It only counts records the actor may read.");
    let _ = writeln!(out, "        return self._client.call(\"metric\", _wire({{\"name\": {} + name, \"filter\": filter, \"group_by\": group_by}}))", literal(&format!("{}.", t.name)));
    // One overload per link, so each gives a page of its own type, when there are two or more to choose between.
    let link_type = |l: &LinkShape| if l.to == "Document" { "Dict[str, Any]".to_string() } else { names.of_type(&l.to).to_string() };
    let signature = "self, id: str, link: {link}, filter: Optional[str] = None, limit: Optional[int] = None, offset: Optional[int] = None";
    if t.links.len() >= 2 {
        for l in &t.links {
            out.push_str("\n    @overload\n");
            let _ = writeln!(out, "    def linked({}) -> Page[{}]: ...", signature.replace("{link}", &format!("Literal[{}]", literal(&l.name))), link_type(l));
        }
    }
    let link_names: Vec<String> = t.links.iter().map(|l| literal(&l.name)).collect();
    let (link, page) = match t.links.as_slice() {
        [] => ("str".to_string(), "Page[Any]".to_string()),
        [one] => (format!("Literal[{}]", literal(&one.name)), format!("Page[{}]", link_type(one))),
        _ => (format!("Literal[{}]", link_names.join(", ")), "Page[Any]".to_string()),
    };
    out.push('\n');
    let _ = writeln!(out, "    def linked({}) -> {page}:", signature.replace("{link}", &link));
    py_doc(out, "        ", "The records a link leads to from one record.");
    let _ = writeln!(out, "        answer = self._client.call(\"linked\", _wire({{\"object\": _object({name}, id), \"link\": link, \"filter\": filter, \"limit\": limit, \"offset\": offset}}))");
    out.push_str("        return _page(answer, _TYPES.get(answer.get(\"type\", \"\")))\n");
    for a in &t.actions {
        let params = names.derived(&t.name, &format!("params:{}", a.name));
        let method = names.method(&a.name);
        out.push('\n');
        if a.creates {
            let _ = writeln!(out, "    def {method}(self, params: Union[{params}, Dict[str, Any]], *, reason: str, key: str, on_behalf_of: Optional[str] = None) -> Dict[str, Any]:");
            py_doc(out, "        ", &one_line(&a.meaning));
            let _ = writeln!(
                out,
                "        return self._client.call(\"run_action\", _wire({{\"type\": {name}, \"action\": {}, \"params\": _wire(params), \"reason\": reason, \"key\": key, \"on_behalf_of\": on_behalf_of}}))",
                literal(&a.name)
            );
        } else {
            let _ = writeln!(out, "    def {method}(self, id: str, params: Union[{params}, Dict[str, Any]], *, reason: str, key: str, on_behalf_of: Optional[str] = None) -> Dict[str, Any]:");
            py_doc(out, "        ", &one_line(&a.meaning));
            let _ = writeln!(
                out,
                "        return self._client.call(\"run_action\", _wire({{\"object\": _object({name}, id), \"action\": {}, \"params\": _wire(params), \"reason\": reason, \"key\": key, \"on_behalf_of\": on_behalf_of}}))",
                literal(&a.name)
            );
        }
    }
}

/// The tools this answers, as the toolkit lists and runs them (see `crate::tools::Tool`).
pub(crate) const TOOLS: &[Tool] = &[
    Tool::unlisted("sdk", |e, c, a| crate::sdk::tool(e, c, a)),
];
