//! The validity rules of spec section 15, plus the security requirements they depend on.

mod actions;
pub mod app;
mod bindings;
mod rules;
mod security;
mod types;

use crate::cel;
use crate::diag::{Diagnostic, Diags, name_fix};
use crate::infer::{Infer, Read, Scope, Ty};
use crate::model::*;
use indexmap::IndexMap;
use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap, HashSet};

pub enum Mem {
    Property(Ty),
    One(String),
    Many(String),
    /// The return type, and whether it's a metric.
    Function(Ty, bool),
    RuleOrAction,
    Missing,
}

#[derive(Debug, Clone)]
pub struct Inverse {
    pub source: String,
    pub cardinality: String,
}

/// A clearance worked out by the compiler: a level's position in `levels`, and compartments.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Need {
    pub level: usize,
    pub compartments: BTreeSet<String>,
}

impl Need {
    pub fn join(&mut self, other: &Need) {
        self.level = self.level.max(other.level);
        self.compartments.extend(other.compartments.iter().cloned());
    }

    /// Whether an actor holding `self` passes `other`.
    pub fn covers(&self, other: &Need) -> bool {
        self.level >= other.level && other.compartments.is_subset(&self.compartments)
    }
}

struct Write {
    action_type: String,
    action: String,
    value: String,
    reads: Vec<Read>,
    target: Target,
    path: String,
}

enum Target {
    Property(String, String),
    System(String),
    /// A parameter an undo fills in: the type, the action and the parameter.
    Param(String, String, String),
}

const PRIMITIVES: [&str; 11] = ["string", "text", "integer", "decimal", "boolean", "date", "timestamp", "money", "place", "enum", "list"];

const RESERVED: [&str; 6] = ["this", "params", "records", "result", "source_missing", "null"];

/// The parts of a record that `shows_first` can put first. Identity always comes first, so it isn't one of them.
const SHOWN_PARTS: [&str; 6] = ["values", "links", "measures", "signals", "history", "actions"];

/// Precomputed checker tables (inverse links, member reads, and inferred security needs), stored inside `Compiled`
/// once at compile time so connections and worker threads never re-run full ontology checking.
#[derive(Debug, Clone, Default)]
pub struct Prechecked {
    pub inverses: HashMap<String, IndexMap<String, Inverse>>,
    pub reads: HashMap<String, Vec<Read>>,
    pub memo: HashMap<String, Need>,
}

pub struct Checker<'a> {
    pub ont: &'a Ontology,
    pub bindings: Option<&'a Bindings>,
    pub profiles: &'a IndexMap<String, Profile>,
    pub diags: RefCell<Diags>,
    pub inverses: HashMap<String, IndexMap<String, Inverse>>,
    /// What each function and rule reads, keyed `Type.name`.
    pub reads: RefCell<HashMap<String, Vec<Read>>>,
    memo: RefCell<HashMap<String, Need>>,
    writes: RefCell<Vec<Write>>,
}

fn is_pascal(name: &str) -> bool {
    name.chars().next().is_some_and(|c| c.is_ascii_uppercase()) && name.chars().all(|c| c.is_ascii_alphanumeric())
}

fn is_snake(name: &str) -> bool {
    name.chars().next().is_some_and(|c| c.is_ascii_lowercase())
        && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

/// Whether SQL holds a `;` that isn't inside quotes or a comment.
fn holds_a_statement_end(sql: &str) -> bool {
    let mut chars = sql.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            ';' => return true,
            '\'' | '"' => {
                for inner in chars.by_ref() {
                    if inner == c {
                        break;
                    }
                }
            }
            '-' if chars.peek() == Some(&'-') => {
                for inner in chars.by_ref() {
                    if inner == '\n' {
                        break;
                    }
                }
            }
            '/' if chars.peek() == Some(&'*') => {
                chars.next();
                let mut last = ' ';
                for inner in chars.by_ref() {
                    if last == '*' && inner == '/' {
                        break;
                    }
                    last = inner;
                }
            }
            _ => {}
        }
    }
    false
}

impl<'a> Checker<'a> {
    pub fn new(ont: &'a Ontology, bindings: Option<&'a Bindings>, profiles: &'a IndexMap<String, Profile>) -> Self {
        let mut inverses: HashMap<String, IndexMap<String, Inverse>> = HashMap::new();
        for (name, t) in &ont.object_types {
            for link in t.links.values() {
                inverses.entry(link.to.clone()).or_default().insert(
                    link.inverse.clone(),
                    Inverse { source: name.clone(), cardinality: link.inverse_cardinality.clone() },
                );
            }
        }
        Self {
            ont,
            bindings,
            profiles,
            diags: RefCell::new(Diags::default()),
            inverses,
            reads: RefCell::new(HashMap::new()),
            memo: RefCell::new(HashMap::new()),
            writes: RefCell::new(Vec::new()),
        }
    }

    /// Reconstructs a `Checker` from a `Compiled` ontology's precomputed tables in O(1) without re-running `run()`.
    pub fn from_compiled(compiled: &'a crate::Compiled) -> Self {
        Self {
            ont: &compiled.ontology,
            bindings: compiled.bindings.as_ref(),
            profiles: &compiled.profiles,
            diags: RefCell::new(Diags::default()),
            inverses: compiled.checked.inverses.clone(),
            reads: RefCell::new(compiled.checked.reads.clone()),
            memo: RefCell::new(compiled.checked.memo.clone()),
            writes: RefCell::new(Vec::new()),
        }
    }

    /// Extracts the precomputed inverse, read, and security-need maps after `run()` completes cleanly.
    pub fn into_prechecked(self) -> Prechecked {
        Prechecked {
            inverses: self.inverses,
            reads: self.reads.into_inner(),
            memo: self.memo.into_inner(),
        }
    }

    fn error(&self, code: &str, path: &str, message: impl Into<String>, fix: impl Into<String>) {
        self.diags.borrow_mut().error(code, path, message, fix);
    }

    fn warn(&self, code: &str, path: &str, message: impl Into<String>, fix: impl Into<String>) {
        self.diags.borrow_mut().warn(code, path, message, fix);
    }

    pub fn type_exists(&self, name: &str) -> bool {
        name == "Document" || self.ont.object_types.contains_key(name)
    }

    pub fn declared_ty(&self, ty: &str, of: Option<&str>, values: &[String]) -> Ty {
        match ty {
            "string" => Ty::Str,
            "text" => Ty::Text,
            "integer" => Ty::Int,
            "decimal" => Ty::Dec,
            "boolean" => Ty::Bool,
            "date" => Ty::Date,
            "timestamp" => Ty::Timestamp,
            "money" => Ty::Money,
            "place" => Ty::Place,
            "enum" => Ty::Enum(values.to_vec()),
            "list" => Ty::List(Box::new(self.declared_ty(of.unwrap_or("string"), None, &[]))),
            other if self.type_exists(other) => Ty::Rec(other.to_string()),
            _ => Ty::Any,
        }
    }

    pub fn member(&self, ty: &str, name: &str) -> Mem {
        if ty == "Document" {
            match name {
                "title" | "kind" | "source" => return Mem::Property(Ty::Str),
                "captured_at" => return Mem::Property(Ty::Timestamp),
                "text" => return Mem::Property(Ty::Text),
                _ => {}
            }
        }
        if name == "source_missing" {
            return Mem::Property(Ty::Bool);
        }
        if let Some(t) = self.ont.object_types.get(ty) {
            if let Some(p) = t.properties.get(name) {
                return Mem::Property(self.declared_ty(&p.ty, p.of.as_deref(), &p.values));
            }
            if let Some(l) = t.links.get(name) {
                return if l.cardinality == "one" { Mem::One(l.to.clone()) } else { Mem::Many(l.to.clone()) };
            }
            if let Some(f) = t.functions.get(name) {
                return Mem::Function(self.declared_ty(&f.returns, f.of.as_deref(), &[]), f.over == "set");
            }
            if t.rules.contains_key(name) || t.actions.contains_key(name) {
                return Mem::RuleOrAction;
            }
        }
        if let Some(inv) = self.inverses.get(ty).and_then(|m| m.get(name)) {
            return if inv.cardinality == "one" { Mem::One(inv.source.clone()) } else { Mem::Many(inv.source.clone()) };
        }
        Mem::Missing
    }

    pub fn member_names(&self, ty: &str) -> Vec<String> {
        let mut names: Vec<String> = Vec::new();
        if ty == "Document" {
            names.extend(["title", "kind", "source", "captured_at", "text"].map(String::from));
        }
        if let Some(t) = self.ont.object_types.get(ty) {
            names.extend(t.properties.keys().cloned());
            names.extend(t.links.keys().cloned());
            names.extend(t.functions.keys().cloned());
        }
        if let Some(m) = self.inverses.get(ty) {
            names.extend(m.keys().cloned());
        }
        names
    }

    fn known_member(&self, ty: &str, name: &str) -> bool {
        !matches!(self.member(ty, name), Mem::Missing)
    }

    /// Type-checks one expression and reports what's wrong. Returns its type and reads.
    pub fn expression(&self, text: &str, scope: Scope<'_>, path: &str) -> Option<(Ty, Vec<Read>, bool, bool)> {
        let expr = match cel::parse(text) {
            Ok(e) => e,
            Err(e) => {
                self.error(
                    "cel_parse",
                    path,
                    format!("This expression doesn't parse: {}, at character {}.", e.message, e.position + 1),
                    "Fix the expression. Section 5 of the spec lists what's allowed.",
                );
                return None;
            }
        };
        // Lifetimes: the inference only borrows the scope for this call.
        let scope: Scope<'_> = scope;
        let mut infer = Infer::new(self, scope, path);
        let ty = infer.expr(&expr);
        let errors: Vec<Diagnostic> = std::mem::take(&mut infer.errors);
        self.diags.borrow_mut().errors.extend(errors);
        Some((ty, std::mem::take(&mut infer.reads), infer.used_records, infer.used_text))
    }

    /// One number of eyes, or a map by level, wherever it's written.
    fn plain_eyes(&self, eyes: &Eyes, at: &str, run_level: &str) {
        const EYES_FIX: &str = "Use 0 (runs at once), 2 (one person approves) or 4 (two people approve). In a map, each key is the level of whoever runs the action. This decides who reviews it, so have a person confirm the number.";
        match eyes {
            Eyes::Fixed(n) => {
                if ![0, 2, 4].contains(n) {
                    self.error("bad_eyes", at, format!("`eyes: {n}` isn't allowed."), EYES_FIX);
                }
            }
            Eyes::ByLevel(map) => {
                for (level, n) in map {
                    if !self.ont.levels.contains(level) {
                        self.error("unknown_level", at, format!("`{level}` isn't a security level."), name_fix(level, self.ont.levels.iter().map(String::as_str)));
                    }
                    if ![0, 2, 4].contains(n) {
                        self.error("bad_eyes", &format!("{at}.{level}"), format!("`eyes: {n}` isn't allowed."), EYES_FIX);
                    }
                }
                if !map.contains_key(run_level) {
                    self.error(
                        "eyes_missing_run_level",
                        at,
                        format!("The map has no entry for `{run_level}`, the level that can run this."),
                        format!("Add `{run_level}:` with 0 (runs at once), 2 (one person approves) or 4 (two people approve). Have a person confirm the number."),
                    );
                }
            }
            // The loader never puts cases inside a case.
            Eyes::When(_) => {}
        }
    }

    fn boolean(&self, text: &str, scope: Scope<'_>, path: &str, what: &str) -> Vec<Read> {
        let Some((ty, reads, _, text_used)) = self.expression(text, scope, path) else { return Vec::new() };
        if ty != Ty::Bool && ty != Ty::Any && ty != Ty::Null {
            self.error("not_boolean", path, format!("{what} must be true or false, but this gives {}.", ty.describe()), "Write a condition.");
        }
        if text_used {
            self.warn(
                "text_in_logic",
                path,
                "This uses a `text` property, which lets untrusted text affect logic.",
                "Use a structured property if you can.",
            );
        }
        reads
    }

    pub fn run(&self) {
        self.top_level();
        self.version_gate();
        self.names();
        self.standard_names();
        for (name, t) in &self.ont.object_types {
            let path = format!("object_types.{name}");
            self.properties(name, t, &path);
            self.links(t, &path);
            self.functions(name, t, &path);
        }
        // Function reads come first, because rules and security build on them.
        self.function_cycles();
        for (name, t) in &self.ont.object_types {
            let path = format!("object_types.{name}");
            self.header(name, t, &path);
            self.rules(name, t, &path);
            self.actions(name, t, &path);
            self.app_actions(name, t, &path);
            self.security(name, t, &path);
            self.tests(name, t, &path);
            self.implements(t, &path);
        }
        self.raise_cycles();
        self.aliases();
        self.write_down();
        self.interfaces_and_documents();
        self.public_names();
        self.capabilities_rules();
        self.bindings_rules();
        self.profiles_rules();
    }

    fn top_level(&self) {
        if !["0.1", "0.2"].contains(&self.ont.language.as_str()) && !self.ont.language.is_empty() {
            self.error(
                "unsupported_language",
                "language",
                format!("Language version {} isn't supported.", self.ont.language),
                "Write `language: \"0.2\"`, or `language: \"0.1\"` for a file that doesn't use what 0.2 adds.",
            );
        }
        if self.ont.levels.is_empty() {
            self.error("no_levels", "levels", "There are no security levels.", "List at least one, lowest first.");
        }
        let mut seen = HashSet::new();
        for level in &self.ont.levels {
            if !seen.insert(level) {
                self.error("duplicate_name", "levels", format!("`{level}` is listed twice."), "List each level once.");
            }
        }
    }
}

/// Where a flag's value keeps its reads, beside the rule's own under `Type.rule`.
pub fn value_key(ty: &str, name: &str) -> String {
    format!("{ty}.{name}#value")
}
