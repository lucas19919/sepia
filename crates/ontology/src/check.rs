//! The validity rules of spec section 15, plus the security requirements they depend on.

use crate::cel;
use crate::diag::{Diagnostic, Diags, name_fix};
use crate::infer::{Infer, Read, Scope, Ty, assignable};
use crate::model::*;
use indexmap::IndexMap;
use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap, HashSet};

pub mod app;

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

    fn names(&self) {
        for name in self.ont.interfaces.keys().chain(self.ont.object_types.keys()) {
            if !is_pascal(name) {
                self.error("bad_name", &format!("object_types.{name}"), format!("`{name}` isn't in PascalCase."), "Name types and interfaces like `PurchaseOrder`.");
            }
        }
        if self.ont.object_types.contains_key("Document") {
            self.error("reserved_name", "object_types.Document", "`Document` is built in.", "Use another name, and link to `Document` if you need to.");
        }
        for name in self.ont.interfaces.keys() {
            if self.ont.object_types.contains_key(name) {
                self.error("name_clash", &format!("interfaces.{name}"), format!("`{name}` is both a type and an interface."), "Rename one of them.");
            }
        }
        for (ty, t) in &self.ont.object_types {
            let path = format!("object_types.{ty}");
            let mut seen: HashMap<&str, &str> = HashMap::new();
            let sections: [(&str, Vec<&str>); 5] = [
                ("property", t.properties.keys().map(String::as_str).collect()),
                ("link", t.links.keys().map(String::as_str).collect()),
                ("function", t.functions.keys().map(String::as_str).collect()),
                ("rule", t.rules.keys().map(String::as_str).collect()),
                ("action", t.actions.keys().map(String::as_str).collect()),
            ];
            for (kind, names) in &sections {
                for name in names {
                    if !is_snake(name) {
                        self.error("bad_name", &format!("{path}.{name}"), format!("`{name}` isn't in snake_case."), "Name members like `days_late`.");
                    }
                    if RESERVED.contains(name) {
                        self.error("reserved_name", &format!("{path}.{name}"), format!("`{name}` is reserved."), "Use another name.");
                    }
                    if let Some(other) = seen.insert(name, kind) {
                        self.error(
                            "name_clash",
                            &format!("{path}.{name}"),
                            format!("`{name}` is both a {other} and a {kind} on {ty}."),
                            "A type's members share one set of names, so rename one.",
                        );
                    }
                }
            }
        }
    }

    fn properties(&self, ty: &str, t: &ObjectType, path: &str) {
        for (name, p) in &t.properties {
            let at = format!("{path}.properties.{name}");
            self.property_shape(p, &at);
            let _ = ty;
        }
    }

    fn property_shape(&self, p: &Property, at: &str) {
        if !p.ty.is_empty() && !PRIMITIVES.contains(&p.ty.as_str()) {
            self.error("unknown_type", at, format!("`{}` isn't a property type.", p.ty), name_fix(&p.ty, PRIMITIVES));
        }
        if p.ty == "enum" && p.values.is_empty() {
            self.error("enum_without_values", at, "An enum needs `values`.", "Add `values`: the allowed names.");
        }
        if p.ty != "enum" && !p.values.is_empty() {
            self.error("values_without_enum", at, "Only an enum has `values`.", "Set `type: enum`, or remove `values`.");
        }
        if p.ty == "list" && p.of.is_none() {
            self.error("list_without_of", at, "A list needs `of`.", "Add `of`: the type of each item.");
        }
        if !["none", "exact", "semantic"].contains(&p.search.as_str()) {
            self.error("bad_value", at, format!("`search: {}` isn't allowed.", p.search), "Use `none`, `exact` or `semantic`.");
        }
    }

    fn links(&self, t: &ObjectType, path: &str) {
        for (name, l) in &t.links {
            let at = format!("{path}.links.{name}");
            if !self.type_exists(&l.to) {
                self.error(
                    "unknown_target",
                    &at,
                    format!("`{}` isn't an object type.", l.to),
                    name_fix(&l.to, self.ont.object_types.keys().map(String::as_str)),
                );
                continue;
            }
            for (field, value) in [("cardinality", &l.cardinality), ("inverse_cardinality", &l.inverse_cardinality)] {
                if !value.is_empty() && value != "one" && value != "many" {
                    self.error("bad_value", &at, format!("`{field}: {value}` isn't allowed."), "Use `one` or `many`.");
                }
            }
            if !l.inverse.is_empty() {
                if !is_snake(&l.inverse) {
                    self.error("bad_name", &at, format!("`{}` isn't in snake_case.", l.inverse), "Name it like `shipments`.");
                }
                if let Some(target) = self.ont.object_types.get(&l.to) {
                    let clash = target.properties.contains_key(&l.inverse)
                        || target.links.contains_key(&l.inverse)
                        || target.functions.contains_key(&l.inverse)
                        || target.rules.contains_key(&l.inverse)
                        || target.actions.contains_key(&l.inverse);
                    if clash {
                        self.error(
                            "inverse_clash",
                            &at,
                            format!("The inverse `{}` clashes with a member of {}.", l.inverse, l.to),
                            "Choose another inverse name.",
                        );
                    }
                }
            }
        }
        // Two links with the same inverse on the same target would overwrite each other.
        let mut seen: HashMap<(String, String), String> = HashMap::new();
        for (ty, t) in &self.ont.object_types {
            for (name, l) in &t.links {
                let key = (l.to.clone(), l.inverse.clone());
                let here = format!("{ty}.{name}");
                if let Some(other) = seen.get(&key) {
                    if other != &here && path.ends_with(ty.as_str()) {
                        self.error(
                            "inverse_clash",
                            &format!("object_types.{ty}.links.{name}"),
                            format!("`{}` is already the inverse of {other}.", l.inverse),
                            "Choose another inverse name.",
                        );
                    }
                } else {
                    seen.insert(key, here);
                }
            }
        }
    }

    fn functions(&self, ty: &str, t: &ObjectType, path: &str) {
        for (name, f) in &t.functions {
            let at = format!("{path}.functions.{name}");
            let is_set = f.over == "set";
            if f.over != "set" && f.over != "record" {
                self.error("bad_value", &at, format!("`over: {}` isn't allowed.", f.over), "Use `record` or `set`.");
            }
            if !f.returns.is_empty() && !PRIMITIVES.contains(&f.returns.as_str()) && !self.type_exists(&f.returns) {
                self.error("unknown_type", &at, format!("`{}` isn't a type a function can return.", f.returns), name_fix(&f.returns, PRIMITIVES));
            }
            if f.returns == "enum" {
                self.error("unknown_type", &at, "A function can't return an enum, because it has no `values`.", "Return a string.");
            }
            if f.returns == "list" && f.of.is_none() {
                self.error("list_without_of", &at, "A function returning a list needs `of`.", "Add `of`: the type of each item.");
            }
            let scope = Scope { ty: Some(ty), records: is_set, ..Scope::default() };
            let Some((got, reads, used_records, used_text)) = self.expression(&f.expression, scope, &format!("{at}.expression")) else {
                continue;
            };
            self.reads.borrow_mut().insert(format!("{ty}.{name}"), reads);
            let want = self.declared_ty(&f.returns, f.of.as_deref(), &[]);
            if !assignable(&got, &want) {
                self.error(
                    "wrong_return",
                    &at,
                    format!("This says it returns {}, but its expression gives {}.", want.describe(), got.describe()),
                    "Change `returns`, or the expression.",
                );
            }
            if is_set && !used_records {
                self.error("set_without_records", &at, "A function with `over: set` must use `records`.", "Work from `records`, or remove `over: set`.");
            }
            if used_text {
                self.warn("text_in_logic", &at, "This uses a `text` property, which lets untrusted text affect logic.", "Use a structured property if you can.");
            }
        }
    }

    fn function_cycles(&self) {
        let reads = self.reads.borrow();
        let is_function = |ty: &str, name: &str| {
            self.ont.object_types.get(ty).is_some_and(|t| t.functions.contains_key(name))
        };
        fn visit(
            key: &str,
            reads: &HashMap<String, Vec<Read>>,
            is_function: &dyn Fn(&str, &str) -> bool,
            stack: &mut Vec<String>,
            done: &mut HashSet<String>,
        ) -> Option<Vec<String>> {
            if let Some(start) = stack.iter().position(|k| k == key) {
                return Some(stack[start..].to_vec());
            }
            if !done.insert(key.to_string()) {
                return None;
            }
            stack.push(key.to_string());
            for read in reads.get(key).into_iter().flatten() {
                if let Read::Member { ty, name } = read
                    && is_function(ty, name)
                    && let Some(cycle) = visit(&format!("{ty}.{name}"), reads, is_function, stack, done)
                {
                    return Some(cycle);
                }
            }
            stack.pop();
            None
        }
        let mut done = HashSet::new();
        let mut keys: Vec<&String> = reads.keys().collect();
        keys.sort();
        for key in keys {
            let mut stack = Vec::new();
            if let Some(cycle) = visit(key, &reads, &is_function, &mut stack, &mut done) {
                let (ty, name) = cycle[0].split_once('.').unwrap_or((&cycle[0], ""));
                let bodies: Vec<String> = cycle
                    .iter()
                    .filter_map(|k| {
                        let (owner, function) = k.split_once('.')?;
                        let f = self.ont.object_types.get(owner)?.functions.get(function)?;
                        Some(format!("`{k}` is \"{}\"", f.expression))
                    })
                    .collect();
                self.error(
                    "function_cycle",
                    &format!("object_types.{ty}.functions.{name}"),
                    format!(
                        "These functions depend on each other: {} -> {}. {}.",
                        cycle.join(" -> "),
                        cycle[0],
                        bodies.join("; ")
                    ),
                    "Read each function's `meaning`, and remove the reference that doesn't belong there. A function can't depend on itself.",
                );
                return;
            }
        }
    }

    /// `shows_first` names parts of a record, other than its identity, which always comes first, and at most five record
    /// functions, each once.
    fn shows_first(&self, ty: &str, t: &ObjectType, path: &str) {
        let at = format!("{path}.shows_first");
        let mut seen: Vec<&str> = Vec::new();
        for part in &t.shows_first.parts {
            if !SHOWN_PARTS.contains(&part.as_str()) {
                self.error(
                    "unknown_part",
                    &format!("{at}.parts"),
                    format!("`{part}` isn't a part of a record that can come first."),
                    format!("Use some of: {}. Identity always comes first.", SHOWN_PARTS.join(", ")),
                );
            } else if seen.contains(&part.as_str()) {
                self.error("repeated", &format!("{at}.parts"), format!("`{part}` is listed twice."), "List each part once.");
            }
            seen.push(part);
        }
        if t.shows_first.measures.len() > 5 {
            self.error("too_many_measures", &format!("{at}.measures"), "There can be at most five measures shown first.", "Keep the five that matter most.");
        }
        let mut seen: Vec<&str> = Vec::new();
        for name in &t.shows_first.measures {
            let record_function = t.functions.get(name).is_some_and(|f| f.over != "set");
            if !record_function {
                let fix = if t.functions.get(name).is_some() {
                    format!("`{name}` is a metric, over many records. Name a record function instead, or add one.")
                } else if t.properties.contains_key(name) {
                    format!("`{name}` is a property. Values are shown already; name a record function, or add one.")
                } else {
                    name_fix(name, t.functions.iter().filter(|(_, f)| f.over != "set").map(|(n, _)| n.as_str()))
                };
                self.error("unknown_member", &format!("{at}.measures"), format!("`{name}` isn't a record function of {ty}."), fix);
            } else if seen.contains(&name.as_str()) {
                self.error("repeated", &format!("{at}.measures"), format!("`{name}` is listed twice."), "List each measure once.");
            }
            seen.push(name);
        }
    }

    /// `when` names a property or record function of the type that's a date or a timestamp, or two for a span.
    fn when(&self, ty: &str, t: &ObjectType, path: &str) {
        let Some(when) = &t.when else { return };
        let at = format!("{path}.when");
        for name in when.members() {
            let ty_of = match (t.properties.get(name), t.functions.get(name)) {
                (Some(p), _) => Some(p.ty.as_str()),
                (None, Some(f)) if f.over != "set" => Some(f.returns.as_str()),
                _ => None,
            };
            match ty_of {
                None => self.error(
                    "unknown_member",
                    &at,
                    format!("`{name}` isn't a property or record function of {ty}."),
                    name_fix(name, t.properties.iter().filter(|(_, p)| matches!(p.ty.as_str(), "date" | "timestamp")).map(|(n, _)| n.as_str())),
                ),
                Some("date" | "timestamp") => {}
                Some(other) => self.error(
                    "type_error",
                    &at,
                    format!("`{name}` is {other}, so it can't say when a record happened."),
                    "Name a `date` or `timestamp` property, or a record function that returns one.",
                ),
            }
        }
        if let When::Span { from, to } = when
            && from == to
        {
            self.error("repeated", &at, format!("The span starts and ends with `{from}`."), "Name the time it starts in `from` and the time it ends in `to`, or write one name for a moment.");
        }
    }

    fn header(&self, ty: &str, t: &ObjectType, path: &str) {
        let is_title = |name: &str| {
            t.properties.contains_key(name) || t.functions.get(name).is_some_and(|f| f.over != "set")
        };
        if !t.title.is_empty() && !is_title(&t.title) {
            self.error(
                "unknown_member",
                &format!("{path}.title"),
                format!("`{}` isn't a property or record function of {ty}.", t.title),
                name_fix(&t.title, t.properties.keys().map(String::as_str)),
            );
        }
        if t.key_properties.len() > 5 {
            self.error("too_many_key_properties", &format!("{path}.key_properties"), "There can be at most five key properties.", "Keep the five that matter most.");
        }
        for k in &t.key_properties {
            if !is_title(k) {
                self.error(
                    "unknown_member",
                    &format!("{path}.key_properties"),
                    format!("`{k}` isn't a property or record function of {ty}."),
                    name_fix(k, t.properties.keys().map(String::as_str)),
                );
            }
        }
        self.shows_first(ty, t, path);
        self.when(ty, t, path);
        for key in &t.identity {
            if key.is_empty() {
                self.error("wrong_shape", &format!("{path}.identity"), "An identity key is empty.", "List at least one property.");
            }
            for part in key {
                if !t.properties.contains_key(part) {
                    self.error(
                        "unknown_member",
                        &format!("{path}.identity"),
                        format!("`{part}` isn't a property of {ty}."),
                        name_fix(part, t.properties.keys().map(String::as_str)),
                    );
                }
            }
        }
    }

    fn rules(&self, ty: &str, t: &ObjectType, path: &str) {
        for (name, r) in &t.rules {
            let at = format!("{path}.rules.{name}");
            let scope = Scope { ty: Some(ty), ..Scope::default() };
            if r.value.is_some() && r.kind != "flag" {
                self.error(
                    "wrong_rule_key",
                    &format!("{at}.value"),
                    "`value` is for flags: it says what's at stake on the record a flag is raised on.",
                    "Remove `value`, or use `kind: flag`.",
                );
            }
            match r.kind.as_str() {
                "invariant" | "flag" if r.measure.is_some() || r.by.is_some() || r.filter.is_some() || r.above.is_some() || r.below.is_some() => {
                    self.error(
                        "wrong_rule_key",
                        &at,
                        "`measure`, `by`, `where`, `above` and `below` are for thresholds.",
                        "Remove them, or use `kind: threshold`.",
                    );
                }
                "invariant" => {
                    if r.when.is_some() {
                        self.error("wrong_rule_key", &at, "An invariant uses `must`, not `when`.", "Rename `when` to `must`.");
                    }
                    if r.severity.is_some() || !r.suggests.is_empty() {
                        self.error("wrong_rule_key", &at, "`severity` and `suggests` are for flags.", "Remove them, or use `kind: flag`.");
                    }
                    match &r.must {
                        Some(e) => {
                            let reads = self.boolean(e, scope, &format!("{at}.must"), "`must`");
                            self.reads.borrow_mut().insert(format!("{ty}.{name}"), reads);
                        }
                        None => self.error("missing_key", &format!("{at}.must"), "An invariant needs `must`.", "Add `must`: what has to hold."),
                    }
                }
                "flag" => {
                    if r.must.is_some() {
                        self.error("wrong_rule_key", &at, "A flag uses `when`, not `must`.", "Rename `must` to `when`.");
                    }
                    match &r.when {
                        Some(e) => {
                            let reads = self.boolean(e, scope, &format!("{at}.when"), "`when`");
                            self.reads.borrow_mut().insert(format!("{ty}.{name}"), reads);
                        }
                        None => self.error("missing_key", &format!("{at}.when"), "A flag needs `when`.", "Add `when`: what raises it."),
                    }
                    if let Some(e) = &r.value {
                        self.rule_value(ty, name, e, &at);
                    }
                    match r.severity.as_deref() {
                        Some("low" | "medium" | "high") => {}
                        Some(other) => self.error("bad_value", &at, format!("`severity: {other}` isn't allowed."), "Use `low`, `medium` or `high`."),
                        None => self.error("missing_key", &format!("{at}.severity"), "A flag needs `severity`.", "Add `low`, `medium` or `high`."),
                    }
                    for s in &r.suggests {
                        if !t.actions.contains_key(s) {
                            self.error(
                                "unknown_action",
                                &format!("{at}.suggests"),
                                format!("`{s}` isn't an action of {ty}."),
                                name_fix(s, t.actions.keys().map(String::as_str)),
                            );
                        }
                    }
                }
                "threshold" => self.threshold(ty, t, name, r, &at),
                "" => {}
                other => self.error("bad_value", &at, format!("`kind: {other}` isn't allowed."), "Use `invariant`, `flag` or `threshold`."),
            }
        }
    }

    /// A flag's value is a number worked out on the record it's raised on, such as an invoice's outstanding amount.
    /// Its reads are kept apart from the rule's, so reading the flag doesn't need what reading its value needs.
    fn rule_value(&self, ty: &str, name: &str, text: &str, at: &str) {
        let path = format!("{at}.value");
        let scope = Scope { ty: Some(ty), ..Scope::default() };
        let Some((value_ty, reads, _, text_used)) = self.expression(text, scope, &path) else { return };
        if !matches!(value_ty, Ty::Int | Ty::Dec | Ty::Money | Ty::Any | Ty::Null) {
            self.error(
                "not_a_number",
                &path,
                format!("`value` must give a number, but this gives {}.", value_ty.describe()),
                "Write an expression that gives an integer, a decimal or money, such as `outstanding`.",
            );
        }
        if text_used {
            self.warn("text_in_logic", &path, "This uses a `text` property, which lets untrusted text affect logic.", "Use a structured property if you can.");
        }
        self.reads.borrow_mut().insert(value_key(ty, name), reads);
    }

    /// The clearance needed to read a flag's value: what the flag needs, and everything its value reads.
    pub fn value_need(&self, ty: &str, name: &str) -> Need {
        let mut need = self.member_need(ty, name);
        let reads = self.reads.borrow().get(&value_key(ty, name)).cloned().unwrap_or_default();
        need.join(&self.reads_need(ty, &reads, ""));
        need
    }

    /// A threshold watches one of the type's metrics: over the records `where` picks, in each group `by` makes, it
    /// raises a flag while the value is past its line.
    fn threshold(&self, ty: &str, t: &ObjectType, name: &str, r: &Rule, at: &str) {
        if r.must.is_some() || r.when.is_some() {
            self.error("wrong_rule_key", at, "A threshold uses `measure` with `above` or `below`, not `must` or `when`.", "Remove `must` and `when`, and say the line with `above` or `below`.");
        }
        if !r.suggests.is_empty() {
            self.error("wrong_rule_key", &format!("{at}.suggests"), "A threshold is about a group of records, not one, so it can't suggest an action.", "Remove `suggests`.");
        }
        match r.severity.as_deref() {
            Some("low" | "medium" | "high") => {}
            Some(other) => self.error("bad_value", at, format!("`severity: {other}` isn't allowed."), "Use `low`, `medium` or `high`."),
            None => self.error("missing_key", &format!("{at}.severity"), "A threshold needs `severity`.", "Add `low`, `medium` or `high`."),
        }
        match (r.above, r.below) {
            (Some(_), Some(_)) => self.error("wrong_rule_key", at, "A threshold has one line, so it takes `above` or `below`, not both.", "Keep one, and write a second rule for the other."),
            (None, None) => self.error("missing_key", &format!("{at}.above"), "A threshold needs a line to cross.", "Add `above` or `below`, with a number."),
            _ => {}
        }
        let mut reads = Vec::new();
        match r.measure.as_deref() {
            Some(measure) => match self.member(ty, measure) {
                Mem::Function(Ty::Int | Ty::Dec | Ty::Money | Ty::Any, true) => reads.push(Read::Member { ty: ty.to_string(), name: measure.to_string() }),
                Mem::Function(_, true) => self.error("not_a_number", &format!("{at}.measure"), format!("`{measure}` doesn't give a number, so it has no line to cross."), "Watch a metric that returns an integer, a decimal or money."),
                Mem::Missing => self.error(
                    "unknown_member",
                    &format!("{at}.measure"),
                    format!("{ty} has no metric `{measure}`."),
                    name_fix(measure, t.functions.iter().filter(|(_, f)| f.over == "set").map(|(n, _)| n.as_str())),
                ),
                _ => self.error("not_a_metric", &format!("{at}.measure"), format!("`{measure}` isn't a metric, so it doesn't work over a group of records."), "Name a function with `over: set`."),
            },
            None => self.error("missing_key", &format!("{at}.measure"), "A threshold needs `measure`.", format!("Add `measure`: a metric of {ty}.")),
        }
        if let Some(by) = r.by.as_deref() {
            let mut here = ty.to_string();
            let steps: Vec<&str> = by.split('.').collect();
            for (i, step) in steps.iter().enumerate() {
                let last = i + 1 == steps.len();
                match self.member(&here, step) {
                    Mem::One(target) => {
                        reads.push(Read::Member { ty: here.clone(), name: step.to_string() });
                        here = target;
                    }
                    Mem::Property(Ty::Text | Ty::List(_)) if last => {
                        self.error("bad_by", &format!("{at}.by"), format!("`{step}` holds free text or a list, so it can't group records."), "Group by a property with one structured value, or a `one` link.");
                        return;
                    }
                    Mem::Property(_) if last => reads.push(Read::Member { ty: here.clone(), name: step.to_string() }),
                    Mem::Missing => {
                        self.error("unknown_member", &format!("{at}.by"), format!("{here} has no `{step}`."), name_fix(step, self.member_names(&here).iter().map(String::as_str)));
                        return;
                    }
                    _ => {
                        self.error("bad_by", &format!("{at}.by"), format!("`{by}` isn't a property or a path of `one` links."), "Group by a property, such as `status`, or follow `one` links to one, such as `customer.segment`.");
                        return;
                    }
                }
            }
        }
        if let Some(filter) = r.filter.as_deref() {
            let scope = Scope { ty: Some(ty), ..Scope::default() };
            reads.extend(self.boolean(filter, scope, &format!("{at}.where"), "`where`"));
        }
        self.reads.borrow_mut().insert(format!("{ty}.{name}"), reads);
    }

    fn actions(&self, ty: &str, t: &ObjectType, path: &str) {
        for (name, a) in &t.actions {
            self.action(ty, t, name, a, &format!("{path}.actions.{name}"));
        }
    }

    fn action(&self, ty: &str, t: &ObjectType, name: &str, a: &Action, at: &str) {
        if a.target != "record" && a.target != "none" {
            self.error("bad_value", at, format!("`target: {}` isn't allowed.", a.target), "Use `record` or `none`.");
        }
        let record = if a.target == "none" { None } else { Some(ty) };
        let scope = Scope { ty: record, params: Some(&a.params), ..Scope::default() };
        for (pname, p) in &a.params {
            let pat = format!("{at}.params.{pname}");
            if !p.ty.is_empty() && !PRIMITIVES.contains(&p.ty.as_str()) && !self.type_exists(&p.ty) {
                self.error("unknown_type", &pat, format!("`{}` isn't a parameter type.", p.ty), name_fix(&p.ty, PRIMITIVES));
            }
            if p.ty == "enum" && p.values.is_empty() {
                self.error("enum_without_values", &pat, "An enum needs `values`.", "Add `values`: the allowed names.");
            }
            if let Some(req) = &p.security {
                self.requirement_names(req, &pat);
            }
        }
        if let Some(cond) = &a.allowed_if {
            let reads = self.boolean(cond, scope.clone(), &format!("{at}.allowed_if"), "`allowed_if`");
            let need = self.reads_need(ty, &reads, name);
            let run = self.run_need(ty, name);
            if !run.covers(&need) {
                self.warn(
                    "allowed_if_probe",
                    &format!("{at}.allowed_if"),
                    "This reads something the `run` clearance can't, so an actor could probe it by trying values.",
                    "Raise `run`, or base the limit on something the actor can read.",
                );
            }
        }
        for (i, item) in a.context.iter().enumerate() {
            let cat = format!("{at}.context[{i}]");
            let Some((_, reads, _, _)) = self.expression(item, Scope { ty: record, ..Scope::default() }, &cat) else { continue };
            let need = self.reads_need(ty, &reads, name);
            let run = self.run_need(ty, name);
            if !run.covers(&need) {
                self.warn(
                    "context_needs_more",
                    &cat,
                    format!("`{item}` needs more clearance than `run`, so some actors will see it as withheld."),
                    "Raise `run`, or accept that it comes back withheld.",
                );
            }
        }
        if a.effects.is_empty() {
            self.error("no_effects", &format!("{at}.effects"), "This action does nothing.", "Add at least one effect.");
        }
        let calls = a.effects.iter().filter(|e| matches!(e, Effect::Call { .. })).count();
        if calls > 1 {
            self.error("too_many_calls", &format!("{at}.effects"), "An action can have only one `call`.", "Split this into separate actions.");
        }
        if calls >= 1 && a.effects.len() > 1 {
            self.error(
                "call_with_effects",
                &format!("{at}.effects"),
                "With a `call`, `effects` holds only that call.",
                "Move the local changes to `on_done`, so they apply only if the call succeeds.",
            );
        }
        if calls == 0 && !a.on_done.is_empty() {
            self.error(
                "on_done_without_call",
                &format!("{at}.on_done"),
                "`on_done` only applies with a `call`.",
                "Move these into `effects`, unless they're already there.",
            );
        }
        let mut result: Option<&IndexMap<String, String>> = None;
        for (i, e) in a.effects.iter().enumerate() {
            let eat = format!("{at}.effects[{i}]");
            if let Effect::Call { system, operation, .. } = e {
                result = self.profiles.get(system).and_then(|p| p.operations.get(operation)).map(|o| &o.returns);
            }
            self.effect(ty, name, e, scope.clone(), &eat);
        }
        let done_scope = Scope { result, ..scope.clone() };
        for (i, e) in a.on_done.iter().enumerate() {
            let eat = format!("{at}.on_done[{i}]");
            if matches!(e, Effect::Call { .. }) {
                self.error("call_in_on_done", &eat, "`on_done` can't hold a `call`.", "An action has one call, so make this a separate action.");
                continue;
            }
            self.effect(ty, name, e, done_scope.clone(), &eat);
        }
        if a.target == "none" && !a.effects.iter().any(|e| matches!(e, Effect::Create { .. })) {
            self.error("target_none_without_create", at, "An action with `target: none` must create a record.", "Add a `create` effect, or remove `target: none`.");
        }
        self.undo(ty, name, t, a, record, at);
    }

    fn undo(&self, ty: &str, name: &str, t: &ObjectType, a: &Action, record: Option<&str>, at: &str) {
        let Undo::Action { action, with } = &a.undo else { return };
        let uat = format!("{at}.undo");
        let Some(target) = t.actions.get(action) else {
            self.error(
                "unknown_action",
                &uat,
                format!("`{action}` isn't an action of this type."),
                name_fix(action, t.actions.keys().map(String::as_str)),
            );
            return;
        };
        for (pname, value) in with {
            let wat = format!("{uat}.with.{pname}");
            let Some(p) = target.params.get(pname) else {
                self.error(
                    "unknown_param",
                    &wat,
                    format!("`{action}` has no parameter `{pname}`."),
                    name_fix(pname, target.params.keys().map(String::as_str)),
                );
                continue;
            };
            let scope = Scope { ty: record, params: Some(&a.params), previous: true, ..Scope::default() };
            let want = self.declared_ty(&p.ty, p.of.as_deref(), &p.values);
            let reads = self.value(value, &want, scope, &wat);
            // Whoever can run the undo can read its parameters, so what fills them can't need more.
            self.writes.borrow_mut().push(Write {
                action_type: ty.to_string(),
                action: name.to_string(),
                value: value.trim().to_string(),
                reads,
                target: Target::Param(ty.to_string(), action.clone(), pname.clone()),
                path: wat.clone(),
            });
        }
        for (pname, p) in &target.params {
            if p.required && !with.contains_key(pname) {
                self.error(
                    "missing_parameter",
                    &uat,
                    format!("`{action}` needs the parameter `{pname}`."),
                    format!("Add `{pname}` under `with`. `previous(property)` gives the value before this action ran."),
                );
            }
        }
    }

    /// Checks a value going into a typed place. A bare enum name is allowed there.
    fn value(&self, text: &str, want: &Ty, scope: Scope<'_>, path: &str) -> Vec<Read> {
        if let Ty::Enum(values) = want {
            if values.iter().any(|v| v == text.trim()) {
                return Vec::new();
            }
            if let Ok(cel::Expr::Str(s)) = cel::parse(text)
                && !values.contains(&s)
            {
                self.error("unknown_enum_value", path, format!("'{s}' isn't one of this enum's values."), name_fix(&s, values.iter().map(String::as_str)));
                return Vec::new();
            }
            if let Ok(cel::Expr::Ident(s)) = cel::parse(text)
                && scope.ty.is_none_or(|t| !self.known_member(t, &s))
            {
                self.error("unknown_enum_value", path, format!("`{s}` isn't one of this enum's values."), name_fix(&s, values.iter().map(String::as_str)));
                return Vec::new();
            }
        }
        let Some((got, reads, _, _)) = self.expression(text, scope, path) else { return Vec::new() };
        if !assignable(&got, want) {
            self.error(
                "wrong_value_type",
                path,
                format!("This needs {}, but the value gives {}.", want.describe(), got.describe()),
                "Change the value so its type fits.",
            );
        }
        reads
    }

    /// `creating` is a record the action makes. No source row stands behind it, so no sync overwrites what it sets.
    #[allow(clippy::too_many_arguments)]
    fn set_values(&self, action_type: &str, action: &str, owner: &str, set: &IndexMap<String, String>, scope: Scope<'_>, at: &str, creating: bool) {
        let Some(t) = self.ont.object_types.get(owner) else { return };
        for (prop, value) in set {
            let pat = format!("{at}.set.{prop}");
            let Some(p) = t.properties.get(prop) else {
                self.error(
                    "unknown_target",
                    &pat,
                    format!("{owner} has no property `{prop}` to set."),
                    name_fix(prop, t.properties.keys().map(String::as_str)),
                );
                continue;
            };
            if value.trim() == "null" && p.required {
                self.error("clear_required", &pat, format!("`{prop}` is required, so it can't be cleared."), "Set a value, or make the property optional.");
                continue;
            }
            let want = self.declared_ty(&p.ty, p.of.as_deref(), &p.values);
            let reads = self.value(value, &want, scope.clone(), &pat);
            self.writes.borrow_mut().push(Write {
                action_type: action_type.to_string(),
                action: action.to_string(),
                value: value.trim().to_string(),
                reads,
                target: Target::Property(owner.to_string(), prop.clone()),
                path: pat.clone(),
            });
            if !creating {
                self.check_source_owned(owner, prop, &pat);
            }
        }
    }

    fn check_source_owned(&self, owner: &str, prop: &str, at: &str) {
        let Some(b) = self.bindings else { return };
        for binding in b.bindings.iter().filter(|x| x.object_type == owner) {
            if let Some(c) = binding.columns.get(prop) {
                let authority = c.authority.as_deref().unwrap_or(&binding.authority);
                if authority == "source" {
                    self.warn(
                        "set_source_owned",
                        at,
                        format!("`{prop}` has `authority: source`, so the next sync will overwrite this."),
                        "Record the outcome in a property with no binding, or call the source.",
                    );
                    return;
                }
            }
        }
    }

    fn link_values(&self, owner: &str, links: &IndexMap<String, String>, scope: Scope<'_>, at: &str) {
        for (link, value) in links {
            let lat = format!("{at}.link.{link}");
            let target = match self.member(owner, link) {
                Mem::One(t) | Mem::Many(t) => t,
                _ => {
                    self.error(
                        "unknown_target",
                        &lat,
                        format!("{owner} has no link `{link}`."),
                        name_fix(link, self.member_names(owner).iter().map(String::as_str)),
                    );
                    continue;
                }
            };
            self.value(value, &Ty::Rec(target), scope.clone(), &lat);
        }
    }

    fn effect(&self, ty: &str, action: &str, e: &Effect, scope: Scope<'_>, at: &str) {
        match e {
            Effect::Set(set) => {
                if scope.ty.is_none() {
                    self.error("no_record", at, "This action has no target record to change.", "Use `create`, or give the action a target.");
                    return;
                }
                self.set_values(ty, action, ty, set, scope, at, false);
            }
            Effect::Link(links) | Effect::Unlink(links) => {
                if scope.ty.is_none() {
                    self.error("no_record", at, "This action has no target record to change.", "Use `create`, or give the action a target.");
                    return;
                }
                self.link_values(ty, links, scope, at);
            }
            Effect::Create { ty: created, set, link } => {
                let Some(t) = self.ont.object_types.get(created) else {
                    self.error(
                        "unknown_target",
                        at,
                        format!("`{created}` isn't an object type."),
                        name_fix(created, self.ont.object_types.keys().map(String::as_str)),
                    );
                    return;
                };
                self.set_values(ty, action, created, set, scope.clone(), at, true);
                self.link_values(created, link, scope, at);
                for (name, p) in &t.properties {
                    if p.required && !set.contains_key(name) {
                        self.error(
                            "create_missing_required",
                            at,
                            format!("{created} needs `{name}`, and this doesn't set it."),
                            format!("Add `{name}` under `set`."),
                        );
                    }
                }
                for (name, l) in &t.links {
                    if l.required && !link.contains_key(name) {
                        self.error(
                            "create_missing_required",
                            at,
                            format!("{created} needs the link `{name}`, and this doesn't set it."),
                            format!("Add `{name}` under `link`."),
                        );
                    }
                }
            }
            Effect::ForEach { path, set } => {
                let Some((got, _, _, _)) = self.expression(path, scope.clone(), &format!("{at}.for_each")) else { return };
                let owner = match got {
                    Ty::List(inner) => match *inner {
                        Ty::Rec(t) => t,
                        _ => String::new(),
                    },
                    _ => String::new(),
                };
                if owner.is_empty() {
                    self.error("for_each_not_records", &format!("{at}.for_each"), "`for_each` needs a list of records.", "Follow a `many` link.");
                    return;
                }
                let inner = Scope { ty: Some(&owner), ..scope };
                self.set_values(ty, action, &owner, set, inner, at, false);
            }
            Effect::Call { system, operation, with } => self.call(ty, action, system, operation, with, scope, at),
            Effect::Delete(value) => self.delete_effect(value, scope, at),
        }
    }

    fn call(&self, ty: &str, action: &str, system: &str, operation: &str, with: &IndexMap<String, String>, scope: Scope<'_>, at: &str) {
        let Some(profile) = self.profiles.get(system) else {
            self.error(
                "unknown_system",
                at,
                format!("There's no connector profile for `{system}`."),
                format!("Add `connectors/{system}.yaml`, or call a system that has one."),
            );
            return;
        };
        if operation.is_empty() {
            return;
        }
        let Some(op) = profile.operations.get(operation) else {
            self.error(
                "unknown_operation",
                at,
                format!("`{system}` has no operation `{operation}`."),
                name_fix(operation, profile.operations.keys().map(String::as_str)),
            );
            return;
        };
        for (pname, value) in with {
            let wat = format!("{at}.with.{pname}");
            let Some(p) = op.params.get(pname) else {
                self.error(
                    "unknown_parameter",
                    &wat,
                    format!("`{system}.{operation}` has no parameter `{pname}`."),
                    name_fix(pname, op.params.keys().map(String::as_str)),
                );
                continue;
            };
            let want = self.declared_ty(&p.ty, None, &[]);
            let reads = self.value(value, &want, scope.clone(), &wat);
            self.writes.borrow_mut().push(Write {
                action_type: ty.to_string(),
                action: action.to_string(),
                value: value.trim().to_string(),
                reads,
                target: Target::System(system.to_string()),
                path: wat.clone(),
            });
        }
        for (pname, p) in &op.params {
            if p.required && !with.contains_key(pname) {
                self.error(
                    "missing_parameter",
                    at,
                    format!("`{system}.{operation}` needs the parameter `{pname}`, of type {}.", p.ty),
                    format!("Add `{pname}: value` under `with`. The value is an expression, such as a property name or `params.x`."),
                );
            }
        }
    }

    fn requirement_names(&self, req: &Requirement, path: &str) {
        if !req.level.is_empty() && !self.ont.levels.contains(&req.level) {
            self.error(
                "unknown_level",
                path,
                format!("`{}` isn't a security level.", req.level),
                name_fix(&req.level, self.ont.levels.iter().map(String::as_str)),
            );
        }
        for c in &req.compartments {
            if !self.ont.compartments.contains(c) {
                self.error(
                    "unknown_compartment",
                    path,
                    format!("`{c}` isn't a compartment."),
                    name_fix(c, self.ont.compartments.iter().map(String::as_str)),
                );
            }
        }
    }

    fn level_index(&self, level: &str) -> usize {
        self.ont.levels.iter().position(|l| l == level).unwrap_or(0)
    }

    pub fn need_of(&self, req: &Requirement) -> Need {
        Need { level: self.level_index(&req.level), compartments: req.compartments.clone() }
    }

    fn security(&self, ty: &str, t: &ObjectType, path: &str) {
        let at = format!("{path}.security");
        let s = &t.security;
        if s.read.level.is_empty() && !s.read.compartments.is_empty() {
            self.error("missing_key", &format!("{at}.read.level"), "`read` needs a level.", "Add `level`.");
        }
        self.requirement_names(&s.read, &format!("{at}.read"));
        let read_level = self.level_index(&s.read.level);
        let parts: [(&str, &IndexMap<String, Requirement>); 4] =
            [("properties", &s.properties), ("links", &s.links), ("functions", &s.functions), ("rules", &s.rules)];
        for (section, map) in parts {
            for (name, req) in map {
                let pat = format!("{at}.{section}.{name}");
                self.requirement_names(req, &pat);
                let exists = match section {
                    "properties" => t.properties.contains_key(name),
                    "links" => t.links.contains_key(name),
                    "rules" => t.rules.contains_key(name),
                    _ => t.functions.contains_key(name),
                };
                if !exists {
                    self.error("unknown_member", &pat, format!("{ty} has no {section} entry `{name}`."), name_fix(name, self.member_names(ty).iter().map(String::as_str)));
                }
                if !req.level.is_empty() && self.level_index(&req.level) < read_level {
                    self.error(
                        "part_below_read",
                        &pat,
                        format!("`{name}` asks for {}, which is below this type's `read`.", req.level),
                        "A part can only add to `read`. Raise it, or lower `read`.",
                    );
                }
            }
        }
        for (name, entry) in &s.actions {
            let aat = format!("{at}.actions.{name}");
            if !t.actions.contains_key(name) {
                self.error("unknown_action", &aat, format!("{ty} has no action `{name}`."), name_fix(name, t.actions.keys().map(String::as_str)));
            }
            self.requirement_names(&entry.run, &format!("{aat}.run"));
            if !entry.run.level.is_empty() && self.level_index(&entry.run.level) < read_level {
                self.error(
                    "run_below_read",
                    &format!("{aat}.run"),
                    format!("`run` asks for {}, which is below this type's `read`.", entry.run.level),
                    "`run` can only add to `read`. Raise it, or lower `read`.",
                );
            }
            let run_level = if entry.run.level.is_empty() { s.read.level.clone() } else { entry.run.level.clone() };
            match &entry.eyes {
                Eyes::When(cases) => {
                    if cases.is_empty() {
                        self.error("empty_eyes", &format!("{aat}.eyes"), "This list of cases is empty.", "Give at least one case, and end with one that has no `when`.");
                    }
                    let action = t.actions.get(name);
                    let record = if action.is_some_and(|a| a.target == "none") { None } else { Some(ty) };
                    for (i, case) in cases.iter().enumerate() {
                        let cat = format!("{aat}.eyes[{i}]");
                        let last = i + 1 == cases.len();
                        match (&case.when, last) {
                            (Some(when), false) => {
                                let scope = Scope { ty: record, params: action.map(|a| &a.params), ..Scope::default() };
                                let reads = self.boolean(when, scope, &format!("{cat}.when"), "`when`");
                                let need = self.reads_need(ty, &reads, name);
                                if !self.run_need(ty, name).covers(&need) {
                                    self.warn(
                                        "eyes_probe",
                                        &format!("{cat}.when"),
                                        "This reads something the `run` clearance can't, so an actor could probe it by trying values and seeing how many eyes come back.",
                                        "Raise `run`, or base the case on something the actor can read.",
                                    );
                                }
                            }
                            (Some(_), true) => self.error(
                                "eyes_last_has_when",
                                &format!("{cat}.when"),
                                "The last case has a `when`, so some values would match no case.",
                                "Leave `when` off the last case, so it covers everything else.",
                            ),
                            (None, false) => self.error(
                                "eyes_case_without_when",
                                &cat,
                                "Only the last case can leave out `when`, so the cases after this one would never apply.",
                                "Add a `when`, or move this case to the end.",
                            ),
                            (None, true) => {}
                        }
                        self.plain_eyes(&case.eyes, &format!("{cat}.eyes"), &run_level);
                    }
                }
                plain => self.plain_eyes(plain, &format!("{aat}.eyes"), &run_level),
            }
        }
        for name in t.actions.keys() {
            if !s.actions.contains_key(name) {
                self.error(
                    "missing_action_security",
                    &format!("{path}.actions.{name}"),
                    format!("The action `{name}` has no entry in `security.actions`."),
                    format!(
                        "Add `{name}: {{ run: {{ level: ... }}, eyes: ... }}` under `security.actions`. Eyes is 0 (runs at once), 2 (one person approves) or 4 (two people approve), so only use 0 for an action that's safe to run with no review."
                    ),
                );
            }
        }
        for (i, raise) in s.raise.iter().enumerate() {
            let rat = format!("{at}.raise[{i}]");
            match raise {
                Raise::When { when, to } => self.raise_when(ty, t, when, to, read_level, &rat),
                Raise::From { link } => {
                    if !matches!(self.member(ty, link), Mem::One(_)) {
                        self.error(
                            "raise_from_not_one",
                            &rat,
                            format!("`from: {link}` must name a `one` link of {ty}."),
                            "A record can only follow one other record.",
                        );
                    }
                }
            }
        }
        for (i, release) in s.releases.iter().enumerate() {
            let rat = format!("{at}.releases[{i}]");
            let is_param = release.to.split_once('.').is_some_and(|(action, param)| t.actions.get(action).is_some_and(|a| a.params.contains_key(param)));
            // Another type's property, for a record an action creates or reaches through a link.
            let is_elsewhere = release.to.split_once('.').is_some_and(|(owner, prop)| self.ont.object_types.get(owner).is_some_and(|o| o.properties.contains_key(prop)));
            if !t.properties.contains_key(&release.to) && !self.profiles.contains_key(&release.to) && !is_param && !is_elsewhere {
                self.error(
                    "unknown_target",
                    &rat,
                    format!("`{}` isn't a system with a profile, a property of {ty} or written Type.property, or an action's parameter.", release.to),
                    "Name a system, a property of this type or of another written Type.property, or a parameter written action.param.",
                );
            }
        }
    }

    fn raise_when(&self, ty: &str, t: &ObjectType, when: &str, to: &str, read_level: usize, at: &str) {
        if !self.ont.levels.iter().any(|l| l == to) {
            self.error("unknown_level", at, format!("`{to}` isn't a security level."), name_fix(to, self.ont.levels.iter().map(String::as_str)));
        } else if self.level_index(to) <= read_level {
            self.error("raise_not_above_read", at, format!("`to: {to}` isn't above this type's `read`."), "Raise to a higher level, or remove this.");
        }
        let reads = self.boolean(when, Scope { ty: Some(ty), ..Scope::default() }, &format!("{at}.when"), "A raise condition");
        let mut stack = reads;
        let mut seen = HashSet::new();
        while let Some(read) = stack.pop() {
            let Read::Member { ty: owner, name } = read else { continue };
            if !seen.insert((owner.clone(), name.clone())) {
                continue;
            }
            let follows_link = owner != ty || (!t.properties.contains_key(&name) && !t.functions.contains_key(&name));
            if follows_link {
                self.error(
                    "raise_follows_link",
                    &format!("{at}.when"),
                    format!("This reads `{owner}.{name}`, but a raise condition may only name properties on the same record."),
                    "Use a property on this record, or `from: link` to follow a linked record.",
                );
                return;
            }
            if let Some(more) = self.reads.borrow().get(&format!("{owner}.{name}")) {
                stack.extend(more.iter().cloned());
            }
        }
    }

    fn raise_cycles(&self) {
        for (ty, t) in &self.ont.object_types {
            let mut seen = vec![ty.clone()];
            let mut current: Vec<&Raise> = t.security.raise.iter().collect();
            let mut owner = ty.clone();
            while let Some(Raise::From { link }) = current.iter().find(|r| matches!(r, Raise::From { .. })) {
                let Mem::One(next) = self.member(&owner, link) else { break };
                if seen.contains(&next) {
                    self.error(
                        "raise_from_cycle",
                        &format!("object_types.{ty}.security.raise"),
                        format!("`from` links form a loop: {} -> {next}.", seen.join(" -> ")),
                        "Remove one `from`, so a record's level has one direction to follow.",
                    );
                    return;
                }
                seen.push(next.clone());
                let Some(nt) = self.ont.object_types.get(&next) else { break };
                current = nt.security.raise.iter().collect();
                owner = next;
            }
        }
    }

    /// The clearance needed to read a member, including the type's `read`, any requirement on the
    /// part, and for a function, everything it reads.
    pub fn member_need(&self, ty: &str, name: &str) -> Need {
        let key = format!("{ty}.{name}");
        if let Some(n) = self.memo.borrow().get(&key) {
            return n.clone();
        }
        // A cycle is reported elsewhere. Storing the base first stops the recursion here.
        let mut need = self.read_need(ty);
        self.memo.borrow_mut().insert(key.clone(), need.clone());
        if let Some(t) = self.ont.object_types.get(ty) {
            if let Some(req) = t.security.properties.get(name) {
                need.join(&self.need_of(req));
            }
            if let Some(req) = t.security.links.get(name) {
                need.join(&self.need_of(req));
            }
            if let Some(req) = t.security.functions.get(name) {
                need.join(&self.need_of(req));
            }
            if let Some(req) = t.security.rules.get(name) {
                need.join(&self.need_of(req));
            }
            // Reading a link reveals the records at its far end, even if it's only counted.
            if let Mem::One(target) | Mem::Many(target) = self.member(ty, name) {
                need.join(&self.read_need(&target));
            }
            // A link matched `on` a property of its target tells whoever reads it which records hold the value the
            // owner names, so reading it needs what reading that property needs.
            for on in self.link_on_properties(ty, name) {
                if let Mem::One(target) | Mem::Many(target) = self.member(ty, name) {
                    need.join(&self.member_need(&target, &on));
                }
            }
            // An inverse is the same link, so it carries the requirement on the declared side.
            if let Some(inverse) = self.inverses.get(ty).and_then(|m| m.get(name))
                && let Some(owner) = self.ont.object_types.get(&inverse.source)
                && let Some((declared, _)) = owner.links.iter().find(|(_, l)| l.to == ty && l.inverse == name)
            {
                if let Some(req) = owner.security.links.get(declared) {
                    need.join(&self.need_of(req));
                }
                for on in self.link_on_properties(&inverse.source, declared) {
                    need.join(&self.member_need(ty, &on));
                }
            }
            if t.functions.contains_key(name) || t.rules.contains_key(name) {
                let reads = self.reads.borrow().get(&key).cloned().unwrap_or_default();
                for read in &reads {
                    if let Read::Member { ty: owner, name: member } = read {
                        let other = self.member_need(owner, member);
                        need.join(&other);
                    }
                }
            }
        }
        self.memo.borrow_mut().insert(key, need.clone());
        need
    }

    pub fn read_need(&self, ty: &str) -> Need {
        if ty == "Document" {
            let mut need = Need::default();
            for kind in self.ont.documents.values() {
                need.join(&self.need_of(&kind.read));
            }
            return need;
        }
        self.ont.object_types.get(ty).map(|t| self.need_of(&t.security.read)).unwrap_or_default()
    }

    pub fn run_need(&self, ty: &str, action: &str) -> Need {
        let mut need = self.read_need(ty);
        if let Some(entry) = self.ont.object_types.get(ty).and_then(|t| t.security.actions.get(action)) {
            need.join(&self.need_of(&entry.run));
        }
        need
    }

    fn param_need(&self, ty: &str, action: &str, param: &str) -> Need {
        let mut need = self.run_need(ty, action);
        if let Some(req) = self
            .ont
            .object_types
            .get(ty)
            .and_then(|t| t.actions.get(action))
            .and_then(|a| a.params.get(param))
            .and_then(|p| p.security.as_ref())
        {
            need.join(&self.need_of(req));
        }
        need
    }

    pub fn reads_need(&self, ty: &str, reads: &[Read], action: &str) -> Need {
        let mut need = Need::default();
        for read in reads {
            match read {
                Read::Member { ty: owner, name } => need.join(&self.member_need(owner, name)),
                Read::Param { name } => need.join(&self.param_need(ty, action, name)),
            }
        }
        need
    }

    fn describe_need(&self, need: &Need) -> String {
        let level = self.ont.levels.get(need.level).map(String::as_str).unwrap_or("no level");
        if need.compartments.is_empty() {
            format!("`{level}`")
        } else {
            let compartments: Vec<&str> = need.compartments.iter().map(String::as_str).collect();
            format!("`{level}` with {}", compartments.join(" and "))
        }
    }

    fn write_down(&self) {
        for w in self.writes.borrow().iter() {
            let value_need = self.reads_need(&w.action_type, &w.reads, &w.action);
            // A property of another type, such as one on a record the action creates, is named with its type.
            let (target_need, target_name) = match &w.target {
                Target::Property(owner, prop) if *owner != w.action_type => (self.member_need(owner, prop), format!("{owner}.{prop}")),
                Target::Property(owner, prop) => (self.member_need(owner, prop), prop.clone()),
                Target::System(system) => {
                    let level = self.profiles.get(system).map(|p| self.level_index(&p.level)).unwrap_or(0);
                    (Need { level, compartments: BTreeSet::new() }, system.clone())
                }
                Target::Param(owner, action, param) => (self.param_need(owner, action, param), format!("{action}.{param}")),
            };
            if target_need.covers(&value_need) {
                continue;
            }
            let released = self
                .ont
                .object_types
                .get(&w.action_type)
                .is_some_and(|t| {
                    t.security.releases.iter().any(|r| {
                        // A bare name still covers a property reached through a link, as it always has.
                        let names = r.to == target_name || matches!(&w.target, Target::Property(_, prop) if r.to == *prop);
                        names && r.fields.iter().any(|f| f.trim() == w.value)
                    })
                });
            if !released {
                self.error(
                    "write_down",
                    &w.path,
                    format!(
                        "`{}` needs {}, but this moves it to `{target_name}`, which only needs {}.",
                        w.value,
                        self.describe_need(&value_need),
                        self.describe_need(&target_need)
                    ),
                    format!(
                        "Send something less sensitive, or protect the target more. If this data really should go there, add `- {{ to: {target_name}, fields: [{}] }}` under `security.releases`. A release is a security decision, so have a person confirm it.",
                        w.value
                    ),
                );
            }
        }
    }

    fn tests(&self, ty: &str, t: &ObjectType, path: &str) {
        for (i, test) in t.tests.iter().enumerate() {
            let at = format!("{path}.tests[{i}]");
            for used in &test.uses {
                let (owner, member) = used.split_once('.').unwrap_or((ty, used));
                if !self.known_member(owner, member) {
                    let hint = name_fix(member, self.member_names(owner).iter().map(String::as_str));
                    self.error("unknown_member", &at, format!("`{used}` doesn't exist."), hint);
                }
            }
        }
    }

    fn compatible(&self, have: &Ty, want: &Ty) -> bool {
        match (have, want) {
            (Ty::Enum(_), Ty::Enum(_)) => true,
            (a, b) => a == b || assignable(a, b),
        }
    }

    fn implements(&self, t: &ObjectType, path: &str) {
        for imp in &t.implements {
            let at = format!("{path}.implements");
            let Some(interface) = self.interface_named(&imp.interface) else {
                let fix = if !self.ont.is_0_2() && crate::load::standard().0.contains_key(&imp.interface) {
                    format!("`{}` is a standard interface of language 0.2. Write `language: \"0.2\"` at the top to use it.", imp.interface)
                } else {
                    name_fix(&imp.interface, self.ont.interfaces.keys().map(String::as_str))
                };
                self.error("unknown_interface", &at, format!("`{}` isn't an interface.", imp.interface), fix);
                continue;
            };
            if self.ont.is_0_2() {
                self.implements_0_2(t, imp, interface, &at);
            }
            let mapped = |name: &str| imp.map.get(name).map(String::as_str).unwrap_or(name).to_string();
            for (name, p) in &interface.properties {
                let own = mapped(name);
                match t.properties.get(&own) {
                    Some(q) => {
                        let have = self.declared_ty(&q.ty, q.of.as_deref(), &q.values);
                        let want = self.declared_ty(&p.ty, p.of.as_deref(), &p.values);
                        if !self.compatible(&have, &want) {
                            self.error(
                                "interface_type_mismatch",
                                &at,
                                format!("`{own}` is {}, but `{}` wants {} for `{name}`.", have.describe(), imp.interface, want.describe()),
                                "Make the types match.",
                            );
                        }
                    }
                    None => self.error(
                        "interface_member_missing",
                        &at,
                        format!("`{}` needs a property `{name}`, and this type has no `{own}`.", imp.interface),
                        format!("Add it, or name your own property with `map: {{ {name}: your_property }}`."),
                    ),
                }
            }
            for name in interface.links.keys() {
                let own = mapped(name);
                if !t.links.contains_key(&own) {
                    self.error(
                        "interface_member_missing",
                        &at,
                        format!("`{}` needs a link `{name}`.", imp.interface),
                        format!("Add it, or name your own link with `map: {{ {name}: your_link }}`."),
                    );
                }
            }
            for (name, f) in &interface.functions {
                let own = mapped(name);
                match t.functions.get(&own) {
                    Some(g) => {
                        let have = self.declared_ty(&g.returns, g.of.as_deref(), &[]);
                        let want = self.declared_ty(&f.returns, f.of.as_deref(), &[]);
                        if !self.compatible(&have, &want) {
                            self.error(
                                "interface_type_mismatch",
                                &at,
                                format!("`{own}` returns {}, but `{}` wants {}.", have.describe(), imp.interface, want.describe()),
                                "Make the types match.",
                            );
                        }
                    }
                    None => self.error(
                        "interface_member_missing",
                        &at,
                        format!("`{}` needs a function `{name}`.", imp.interface),
                        format!("Add it, or name your own function with `map: {{ {name}: your_function }}`."),
                    ),
                }
            }
            for name in &interface.actions {
                let own = mapped(name);
                if !t.actions.contains_key(&own) {
                    self.error(
                        "interface_member_missing",
                        &at,
                        format!("`{}` needs an action `{name}`.", imp.interface),
                        format!("Add it, or name your own action with `map: {{ {name}: your_action }}`."),
                    );
                }
            }
        }
    }

    fn aliases(&self) {
        // Metrics and object types share one pool across the ontology; anything else only clashes
        // with its own kind on its own type.
        let mut global: HashMap<String, String> = HashMap::new();
        let mut global_alias = |alias: &str, owner: String, at: &str| {
            let key = alias.to_lowercase();
            if let Some(other) = global.get(&key) {
                if other != &owner {
                    self.error(
                        "alias_clash",
                        at,
                        format!("The alias `{alias}` points at both {other} and {owner}."),
                        "The same word must mean one thing. Keep it on whichever it really means, and remove it from the other.",
                    );
                }
            } else {
                global.insert(key, owner);
            }
        };
        for (ty, t) in &self.ont.object_types {
            for alias in &t.aliases {
                global_alias(alias, ty.clone(), &format!("object_types.{ty}.aliases"));
            }
            for (name, f) in &t.functions {
                if f.over == "set" {
                    for alias in &f.aliases {
                        global_alias(alias, format!("{ty}.{name}"), &format!("object_types.{ty}.functions.{name}.aliases"));
                    }
                }
            }
        }
        for (ty, t) in &self.ont.object_types {
            let sections: [(&str, Vec<(&String, &Vec<String>)>); 5] = [
                ("properties", t.properties.iter().map(|(k, v)| (k, &v.aliases)).collect()),
                ("links", t.links.iter().map(|(k, v)| (k, &v.aliases)).collect()),
                ("functions", t.functions.iter().filter(|(_, v)| v.over != "set").map(|(k, v)| (k, &v.aliases)).collect()),
                ("rules", t.rules.iter().map(|(k, v)| (k, &v.aliases)).collect()),
                ("actions", t.actions.iter().map(|(k, v)| (k, &v.aliases)).collect()),
            ];
            for (section, items) in sections {
                let mut seen: HashMap<String, &String> = HashMap::new();
                for (name, aliases) in items {
                    for alias in aliases {
                        if let Some(other) = seen.insert(alias.to_lowercase(), name)
                            && other != name
                        {
                            self.error(
                                "alias_clash",
                                &format!("object_types.{ty}.{section}.{name}.aliases"),
                                format!("The alias `{alias}` points at both `{other}` and `{name}`."),
                                "The same word must mean one thing. Keep it on whichever it really means, and remove it from the other.",
                            );
                        }
                    }
                }
            }
        }
    }

    fn interfaces_and_documents(&self) {
        for (name, i) in &self.ont.interfaces {
            for (pname, p) in &i.properties {
                self.property_shape(p, &format!("interfaces.{name}.properties.{pname}"));
            }
        }
        for (name, kind) in &self.ont.documents {
            self.requirement_names(&kind.read, &format!("documents.kinds.{name}.read"));
        }
    }

    fn bindings_rules(&self) {
        let Some(b) = self.bindings else { return };
        self.source_levels(b);
        for (i, binding) in b.bindings.iter().enumerate() {
            self.binding(b, binding, &format!("bindings.bindings[{i}]"));
            if self.ont.object_types.contains_key(&binding.object_type) {
                self.source_floors(b, binding, &format!("bindings.bindings[{i}]"));
            }
        }
        for (ty, t) in &self.ont.object_types {
            let bound: Vec<&Binding> = b.bindings.iter().filter(|x| &x.object_type == ty).collect();
            let creates = self.ont.object_types.values().any(|o| {
                o.actions.values().any(|a| {
                    a.effects.iter().chain(a.on_done.iter()).any(|e| matches!(e, Effect::Create { ty: c, .. } if c == ty))
                })
            });
            if bound.is_empty() && !creates {
                self.warn(
                    "type_unbound",
                    &format!("object_types.{ty}"),
                    format!("{ty} has no binding and no action that creates it, so it stays empty."),
                    "Add a binding, or an action with `create`.",
                );
            }
            for (name, p) in &t.properties {
                let in_binding = bound.iter().any(|x| x.columns.contains_key(name));
                let set_by_action = t.actions.values().any(|a| {
                    a.effects.iter().chain(a.on_done.iter()).any(|e| match e {
                        Effect::Set(s) => s.contains_key(name),
                        _ => false,
                    })
                }) || self.ont.object_types.values().any(|o| {
                    o.actions.values().any(|a| {
                        a.effects.iter().any(|e| matches!(e, Effect::Create { ty: c, set, .. } if c == ty && set.contains_key(name)))
                    })
                });
                if p.required && !in_binding && !set_by_action {
                    self.warn(
                        "required_unbound",
                        &format!("object_types.{ty}.properties.{name}"),
                        format!("`{name}` is required, but no binding or action sets it."),
                        "Bind it, or make it optional.",
                    );
                }
                let filling: Vec<i64> =
                    bound.iter().filter_map(|x| x.columns.get(name).map(|c| c.priority.unwrap_or(x.priority))).collect();
                let tied = filling.iter().enumerate().any(|(i, a)| filling[i + 1..].contains(a));
                if tied && !t.identity.is_empty() {
                    self.warn(
                        "priority_tie",
                        &format!("object_types.{ty}.properties.{name}"),
                        format!("Several bindings fill `{name}` with the same priority, so the one listed first wins."),
                        "Give the binding you trust most a lower `priority`, on the binding or on this column.",
                    );
                }
            }
            if !bound.is_empty() {
                for key in &t.identity {
                    if let Some(missing) = key.iter().find(|p| !bound.iter().any(|x| x.columns.contains_key(*p))) {
                        self.warn(
                            "identity_unbound",
                            &format!("object_types.{ty}.identity"),
                            format!("The key [{}] can never match, because no binding fills `{missing}`.", key.join(", ")),
                            "Bind it in at least one binding, or remove this key.",
                        );
                    }
                }
            }
        }
    }

    /// The source a binding reads from.
    fn source_of(binding: &Binding) -> &str {
        binding.source.as_deref().or_else(|| binding.from.as_deref().and_then(|f| f.split('.').next())).unwrap_or_default()
    }

    fn binding(&self, b: &Bindings, binding: &Binding, at: &str) {
        let Some(t) = self.ont.object_types.get(&binding.object_type) else {
            self.error(
                "unknown_target",
                at,
                format!("`{}` isn't an object type.", binding.object_type),
                name_fix(&binding.object_type, self.ont.object_types.keys().map(String::as_str)),
            );
            return;
        };
        let unknown_source = |source: &str, path: &str| {
            if !b.sources.contains_key(source) {
                self.error("unknown_source", path, format!("`{source}` isn't a source."), name_fix(source, b.sources.keys().map(String::as_str)));
            }
        };
        let query_only = || {
            if binding.where_clause.is_some() {
                self.error("where_with_query", &format!("{at}.where"), "`where` only goes with `from`.", "Put the condition in the query.");
            }
            if binding.incremental.is_some() {
                self.error(
                    "incremental_with_query",
                    &format!("{at}.incremental"),
                    "`incremental` only goes with `from`, because a query can read several tables.",
                    "Bind the table with `from`, or read it whole.",
                );
            }
        };
        match (&binding.from, &binding.query, &binding.source, binding.sources.is_empty()) {
            (Some(from), None, None, true) => unknown_source(from.split('.').next().unwrap_or_default(), &format!("{at}.from")),
            (None, Some(_), Some(source), true) => {
                unknown_source(source, &format!("{at}.source"));
                query_only();
            }
            (None, Some(_), None, false) => {
                let sat = format!("{at}.sources");
                if binding.sources.len() < 2 {
                    self.error("one_source_joined", &sat, "`sources` names the sources a query joins, so it needs two or more.", "Use `source` for a query over one source.");
                }
                for (i, source) in binding.sources.iter().enumerate() {
                    unknown_source(source, &sat);
                    if binding.sources[..i].contains(source) {
                        self.error("bad_value", &sat, format!("`{source}` is listed twice."), "List each source once.");
                    }
                    // A record's ID starts with its sources' names joined by `+`, then `:`, so a name can't hold either.
                    if source.contains(['+', ':']) {
                        self.error("bad_value", &sat, format!("`{source}` can't be joined, because its name holds `+` or `:`."), "Rename the source without them.");
                    }
                }
                query_only();
            }
            _ => self.error(
                "bad_binding_source",
                at,
                "A binding needs either `from`, or `source` and `query`, or `sources` and `query`.",
                "Use `from: source.schema.table`, `source` with a `query`, or `sources: [a, b]` with a `query` that joins them.",
            ),
        }
        let joined = !binding.sources.is_empty();
        if !joined && !binding.row_keys.is_empty() {
            self.error("row_keys_without_sources", &format!("{at}.row_keys"), "`row_keys` is for a binding over several sources.", "Remove it, or list the sources the query joins in `sources`.");
        }
        for source in binding.row_keys.keys() {
            if joined && !binding.sources.contains(source) {
                self.error("unknown_source", &format!("{at}.row_keys.{source}"), format!("`{source}` isn't one of this binding's sources."), name_fix(source, binding.sources.iter().map(String::as_str)));
            }
        }
        let mut written: Vec<(String, &str)> = Vec::new();
        written.extend(binding.query.as_deref().map(|text| (format!("{at}.query"), text)));
        written.extend(binding.where_clause.as_deref().map(|text| (format!("{at}.where"), text)));
        written.extend(binding.columns.iter().filter_map(|(name, column)| column.sql.as_deref().map(|text| (format!("{at}.columns.{name}.sql"), text))));
        written.extend(binding.links.iter().filter_map(|(name, link)| link.sql.as_deref().map(|text| (format!("{at}.links.{name}.sql"), text))));
        for (path, text) in written {
            if holds_a_statement_end(text) {
                self.error("several_statements", &path, "This has to be one statement, so it can't hold a `;`.", "Take the `;` out, or put it inside quotes if it's part of a value.");
            }
        }
        if !["source", "sepia"].contains(&binding.authority.as_str()) {
            self.error("bad_value", &format!("{at}.authority"), format!("`authority: {}` isn't allowed.", binding.authority), "Use `source` or `sepia`.");
        }
        if binding.mode == "live" {
            self.error("live_not_supported", &format!("{at}.mode"), "`mode: live` isn't in this version.", "Use `mode: copied`.");
        } else if binding.mode != "copied" {
            self.error("bad_value", &format!("{at}.mode"), format!("`mode: {}` isn't allowed.", binding.mode), "Use `copied`.");
        }
        for (name, column) in &binding.columns {
            let cat = format!("{at}.columns.{name}");
            let Some(p) = t.properties.get(name) else {
                self.error(
                    "unknown_target",
                    &cat,
                    format!("{} has no property `{name}`.", binding.object_type),
                    name_fix(name, t.properties.keys().map(String::as_str)),
                );
                continue;
            };
            match (&column.from, &column.sql) {
                (Some(_), Some(_)) => self.error("bad_column", &cat, "A column has `from` or `sql`, not both.", "Remove one."),
                (None, None) => self.error("bad_column", &cat, "A column needs `from` or `sql`.", "Add the source column, or a SQL expression."),
                _ => {}
            }
            if !column.map.is_empty() {
                if p.ty != "enum" {
                    self.error("map_without_enum", &cat, "`map` is for enum properties.", "Remove `map`, or make the property an enum.");
                }
                for value in column.map.values() {
                    if !p.values.contains(value) {
                        self.error(
                            "unknown_enum_value",
                            &cat,
                            format!("`{value}` isn't one of `{name}`'s values."),
                            name_fix(value, p.values.iter().map(String::as_str)),
                        );
                    }
                }
            }
            if p.ty == "money" && column.currency.is_none() && column.currency_from.is_none() {
                self.error(
                    "missing_currency",
                    &cat,
                    format!("`{name}` is money, so it needs a currency."),
                    "Add `currency: EUR`, or `currency_from` naming the column that holds each row's currency.",
                );
            }
            if column.currency.is_some() && column.currency_from.is_some() {
                self.error("bad_column", &cat, "A column has `currency` or `currency_from`, not both.", "Remove one.");
            }
            if p.ty != "money" && (column.currency.is_some() || column.currency_from.is_some()) {
                self.error("bad_column", &cat, format!("`{name}` isn't money, so it has no currency."), "Remove it, or make the property money.");
            }
            if let Some(a) = &column.authority
                && !["source", "sepia"].contains(&a.as_str())
            {
                self.error("bad_value", &cat, format!("`authority: {a}` isn't allowed."), "Use `source` or `sepia`.");
            }
            if let Some(source) = &column.source {
                if !joined {
                    self.error("column_source_without_sources", &format!("{cat}.source"), "A column only names its source in a binding over several sources.", "Remove `source`: this binding reads one source.");
                } else if !binding.sources.contains(source) {
                    self.error("unknown_source", &format!("{cat}.source"), format!("`{source}` isn't one of this binding's sources."), name_fix(source, binding.sources.iter().map(String::as_str)));
                } else if !binding.row_keys.contains_key(source) {
                    self.error(
                        "missing_row_key",
                        &format!("{at}.row_keys"),
                        format!("`{name}` comes from `{source}`, but `row_keys` doesn't say which of the query's columns holds `{source}`'s key for the row."),
                        format!("Add `{source}: <column>` to `row_keys`, so the value can say which row it came from."),
                    );
                }
            }
        }
        for (name, link) in &binding.links {
            let lat = format!("{at}.links.{name}");
            let columns = &link.columns;
            match self.member(&binding.object_type, name) {
                Mem::One(target) | Mem::Many(target) => {
                    if let Some(on) = &link.on {
                        self.link_on(b, binding, name, &target, on, &lat);
                        continue;
                    }
                    if joined {
                        self.error(
                            "link_from_joined",
                            &lat,
                            "A row joined from several sources holds no one source's keys, so a link from it is matched on a property.",
                            format!("Add `on` naming the property of {target} this column holds."),
                        );
                        continue;
                    }
                    // A link's columns hold the key of the target's binding from the same source, in order.
                    let source = Self::source_of(binding);
                    let targets: Vec<&Binding> = b.bindings.iter().filter(|x| x.object_type == target).collect();
                    match targets.iter().find(|x| Self::source_of(x) == source) {
                        Some(tb) if tb.source_key.len() != columns.len() => self.error(
                            "link_key_mismatch",
                            &lat,
                            format!("This gives {} column(s), but {target}'s `source_key` has {}.", columns.len(), tb.source_key.len()),
                            "List one column per part of the target's `source_key`, in the same order.",
                        ),
                        None if !targets.is_empty() => self.error(
                            "link_other_source",
                            &lat,
                            format!("This link's column holds a key from `{source}`, but {target} has no binding from `{source}`."),
                            format!("Bind {target} from `{source}`, match the link `on` one of {target}'s properties, or bind it where {target}'s keys are held."),
                        ),
                        _ => {}
                    }
                }
                _ => self.error(
                    "unknown_target",
                    &lat,
                    format!("{} has no link `{name}`.", binding.object_type),
                    name_fix(name, self.member_names(&binding.object_type).iter().map(String::as_str)),
                ),
            }
        }
    }

    /// The target's properties a link is matched `on`, in any binding.
    fn link_on_properties(&self, ty: &str, link: &str) -> Vec<String> {
        let Some(b) = self.bindings else { return Vec::new() };
        let mut on: Vec<String> = b
            .bindings
            .iter()
            .filter(|x| x.object_type == ty)
            .filter_map(|x| x.links.get(link).and_then(|l| l.on.clone()))
            .collect();
        on.sort();
        on.dedup();
        on
    }

    /// A link matched on a property of its target: a `one` link bound by its own name, on a property the target has,
    /// that some binding fills.
    fn link_on(&self, b: &Bindings, binding: &Binding, name: &str, target: &str, on: &str, lat: &str) {
        match self.ont.object_types.get(&binding.object_type).and_then(|t| t.links.get(name)) {
            None => {
                self.error(
                    "link_on_inverse",
                    lat,
                    format!("`{name}` is the other end of a link, and only a link bound by its own name can be matched `on` a property."),
                    format!("Bind it from {target}, by the link's own name, with `on` naming one of {}'s properties.", binding.object_type),
                );
                return;
            }
            Some(l) if l.cardinality != "one" => {
                self.error(
                    "link_on_many",
                    lat,
                    format!("`{name}` is a `many` link, and only a `one` link can be matched `on` a property."),
                    "Bind it from the other end, or make it a `one` link.",
                );
                return;
            }
            Some(_) => {}
        }
        let Some(property) = self.ont.object_types.get(target).and_then(|t| t.properties.get(on)) else {
            let names: Vec<String> = self.ont.object_types.get(target).map(|t| t.properties.keys().cloned().collect()).unwrap_or_default();
            self.error("unknown_property", &format!("{lat}.on"), format!("{target} has no property `{on}`."), name_fix(on, names.iter().map(String::as_str)));
            return;
        };
        if property.ty == "money" {
            self.error(
                "bad_link_binding",
                &format!("{lat}.on"),
                format!("`{on}` is money, and a link can't be matched on an amount."),
                "Match it on a property that identifies the record, such as a number or a code.",
            );
            return;
        }
        if !b.bindings.iter().any(|x| x.object_type == target && x.columns.contains_key(on)) {
            self.warn(
                "link_never_matches",
                &format!("{lat}.on"),
                format!("No binding fills {target}'s `{on}`, so this link never finds a record."),
                format!("Bind `{on}` in one of {target}'s bindings, or match on another property."),
            );
        }
    }

    fn profiles_rules(&self) {
        for (system, p) in self.profiles {
            self.profile_meets(system, p);
            let at = format!("connectors.{system}");
            if !p.level.is_empty() && !self.ont.levels.contains(&p.level) {
                self.error(
                    "unknown_level",
                    &format!("{at}.security.level"),
                    format!("`{}` isn't a security level.", p.level),
                    name_fix(&p.level, self.ont.levels.iter().map(String::as_str)),
                );
            }
            for (name, op) in &p.operations {
                for (pname, param) in &op.params {
                    if !PRIMITIVES.contains(&param.ty.as_str()) {
                        self.error(
                            "unknown_type",
                            &format!("{at}.operations.{name}.params.{pname}"),
                            format!("`{}` isn't a parameter type.", param.ty),
                            name_fix(&param.ty, PRIMITIVES),
                        );
                    }
                }
            }
        }
    }
}

/// Where a flag's value keeps its reads, beside the rule's own under `Type.rule`.
pub fn value_key(ty: &str, name: &str) -> String {
    format!("{ty}.{name}#value")
}
