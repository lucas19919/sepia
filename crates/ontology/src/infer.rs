//! Type-checks one CEL expression against the ontology, and records what it reads, because security
//! requirements are worked out from reads.

use crate::cel::{BinaryOp, Expr, UnaryOp};
use crate::check::{Checker, Mem};
use crate::diag::{Diagnostic, name_fix};
use crate::model::Param;
use indexmap::IndexMap;

#[derive(Debug, Clone, PartialEq)]
pub enum Ty {
    /// Already reported, or unknowable at compile time. Nothing further is reported about it.
    Any,
    Null,
    Bool,
    Int,
    Dec,
    Str,
    Text,
    Date,
    Timestamp,
    Money,
    /// Where something is, as a latitude and longitude. It's only ever compared with null.
    Place,
    Enum(Vec<String>),
    Rec(String),
    List(Box<Ty>),
}

impl Ty {
    pub fn describe(&self) -> String {
        match self {
            Ty::Any => "unknown".into(),
            Ty::Null => "null".into(),
            Ty::Bool => "boolean".into(),
            Ty::Int => "integer".into(),
            Ty::Dec => "decimal".into(),
            Ty::Str => "string".into(),
            Ty::Text => "text".into(),
            Ty::Date => "date".into(),
            Ty::Timestamp => "timestamp".into(),
            Ty::Money => "money".into(),
            Ty::Place => "a place".into(),
            Ty::Enum(_) => "enum".into(),
            Ty::Rec(t) => format!("a {t} record"),
            Ty::List(inner) => format!("list of {}", inner.describe()),
        }
    }

    fn is_number(&self) -> bool {
        matches!(self, Ty::Int | Ty::Dec)
    }

    fn is_day(&self) -> bool {
        matches!(self, Ty::Date | Ty::Timestamp)
    }

    fn is_string(&self) -> bool {
        matches!(self, Ty::Str | Ty::Text | Ty::Enum(_))
    }

    fn open(&self) -> bool {
        matches!(self, Ty::Any | Ty::Null)
    }
}

/// The most steps `reachable` may follow, so a chain always ends and its cost stays bounded.
pub const MOST_REACHABLE_STEPS: usize = 10;

/// Whether a value of type `from` can go where `to` is wanted.
pub fn assignable(from: &Ty, to: &Ty) -> bool {
    match (from, to) {
        (Ty::Any | Ty::Null, _) | (_, Ty::Any) => true,
        (Ty::Int, Ty::Dec) => true,
        (Ty::Enum(_), Ty::Str | Ty::Text) | (Ty::Str, Ty::Text) | (Ty::Text, Ty::Str) | (Ty::Str, Ty::Enum(_)) => true,
        (Ty::Enum(_), Ty::Enum(_)) => true,
        (Ty::List(a), Ty::List(b)) => assignable(a, b),
        (a, b) => a == b,
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Read {
    Member { ty: String, name: String },
    Param { name: String },
}

#[derive(Clone, Default)]
pub struct Scope<'s> {
    pub ty: Option<&'s str>,
    pub params: Option<&'s IndexMap<String, Param>>,
    pub records: bool,
    pub result: Option<&'s IndexMap<String, String>>,
    pub previous: bool,
}

pub struct Infer<'c, 'a> {
    pub checker: &'c Checker<'a>,
    pub scope: Scope<'c>,
    pub locals: Vec<(String, Ty)>,
    pub reads: Vec<Read>,
    pub path: String,
    pub errors: Vec<Diagnostic>,
    pub used_records: bool,
    pub used_text: bool,
}

impl<'c, 'a> Infer<'c, 'a> {
    pub fn new(checker: &'c Checker<'a>, scope: Scope<'c>, path: &str) -> Self {
        Self {
            checker,
            scope,
            locals: Vec::new(),
            reads: Vec::new(),
            path: path.to_string(),
            errors: Vec::new(),
            used_records: false,
            used_text: false,
        }
    }

    fn error(&mut self, code: &str, message: impl Into<String>, fix: impl Into<String>) -> Ty {
        self.errors.push(Diagnostic::new(code, &self.path, message, fix));
        Ty::Any
    }

    pub fn expr(&mut self, e: &Expr) -> Ty {
        match e {
            Expr::Null => Ty::Null,
            Expr::Bool(_) => Ty::Bool,
            Expr::Int(_) => Ty::Int,
            Expr::Dec(_) => Ty::Dec,
            Expr::Str(_) => Ty::Str,
            Expr::List(items) => {
                let mut item = Ty::Null;
                for x in items {
                    let t = self.expr(x);
                    if item == Ty::Null {
                        item = t;
                    } else if !assignable(&t, &item) && !assignable(&item, &t) {
                        self.error(
                            "type_error",
                            format!("This list mixes {} and {}.", item.describe(), t.describe()),
                            "Use values of one type.",
                        );
                    }
                }
                Ty::List(Box::new(item))
            }
            Expr::Ident(name) => self.ident(name),
            Expr::Member(base, name) => self.member(base, name),
            Expr::Call(name, args) => self.call(name, args),
            Expr::Method(recv, name, args) => self.method(recv, name, args),
            Expr::Unary(op, x) => {
                let t = self.expr(x);
                match op {
                    UnaryOp::Not if t == Ty::Bool || t.open() => Ty::Bool,
                    UnaryOp::Not => self.error("type_error", format!("`!` needs a boolean, not {}.", t.describe()), "Use a boolean."),
                    UnaryOp::Neg if t.is_number() || t == Ty::Money => t,
                    UnaryOp::Neg if t.open() => Ty::Any,
                    UnaryOp::Neg => self.error("type_error", format!("`-` needs a number, not {}.", t.describe()), "Use a number."),
                }
            }
            Expr::Binary(op, l, r) => self.binary(*op, l, r),
            Expr::Ternary(c, a, b) => {
                let cond = self.expr(c);
                if cond != Ty::Bool && !cond.open() {
                    self.error(
                        "type_error",
                        format!("A ternary's condition must be a boolean, not {}.", cond.describe()),
                        "Use a boolean condition.",
                    );
                }
                let ta = self.expr(a);
                let tb = self.expr(b);
                self.unify(ta, tb)
            }
        }
    }

    fn unify(&mut self, a: Ty, b: Ty) -> Ty {
        if a == Ty::Null || a == Ty::Any {
            b
        } else if b == Ty::Null || b == Ty::Any {
            a
        } else if assignable(&a, &b) {
            b
        } else if assignable(&b, &a) {
            a
        } else {
            self.error(
                "type_error",
                format!("The two branches give {} and {}.", a.describe(), b.describe()),
                "Make both branches the same type.",
            )
        }
    }

    fn ident(&mut self, name: &str) -> Ty {
        if let Some((_, t)) = self.locals.iter().rev().find(|(n, _)| n == name) {
            return t.clone();
        }
        match name {
            "this" => match self.scope.ty {
                Some(t) => Ty::Rec(t.to_string()),
                None => self.error("no_record", "`this` means nothing here, because there's no record.", "Remove `this`."),
            },
            "records" => {
                if self.scope.records {
                    self.used_records = true;
                    let t = self.scope.ty.unwrap_or_default().to_string();
                    Ty::List(Box::new(Ty::Rec(t)))
                } else {
                    self.error(
                        "records_outside_set",
                        "`records` only exists in a function with `over: set`.",
                        "Add `over: set`, or remove `records`.",
                    )
                }
            }
            "params" | "result" => self.error("bare_scope", format!("`{name}` needs a name after it."), format!("Write `{name}.x`.")),
            _ => match self.scope.ty {
                Some(t) => {
                    let t = t.to_string();
                    self.access(&t, name)
                }
                None => self.error(
                    "no_record",
                    format!("`{name}` means nothing here, because this action has no target record."),
                    "Use `params.x`, or give the action a target.",
                ),
            },
        }
    }

    fn member(&mut self, base: &Expr, name: &str) -> Ty {
        if let Expr::Ident(root) = base
            && !self.locals.iter().any(|(n, _)| n == root)
        {
            if root == "params" {
                return self.param(name);
            }
            if root == "result" {
                return self.result(name);
            }
        }
        let t = self.expr(base);
        self.follow(&t, name)
    }

    fn param(&mut self, name: &str) -> Ty {
        let Some(params) = self.scope.params else {
            return self.error(
                "params_outside_action",
                "`params` only exists inside an action.",
                "Remove it, or move this into an action.",
            );
        };
        match params.get(name) {
            Some(p) => {
                self.reads.push(Read::Param { name: name.to_string() });
                self.checker.declared_ty(&p.ty, p.of.as_deref(), &p.values)
            }
            None => {
                let options: Vec<&str> = params.keys().map(String::as_str).collect();
                self.error(
                    "unknown_param",
                    format!("This action has no parameter `{name}`."),
                    name_fix(name, options),
                )
            }
        }
    }

    fn result(&mut self, name: &str) -> Ty {
        let Some(result) = self.scope.result else {
            return self.error(
                "result_outside_on_done",
                "`result` only exists in `on_done`.",
                "Remove it, or move this into `on_done`.",
            );
        };
        match result.get(name) {
            Some(ty) => self.checker.declared_ty(ty, None, &[]),
            None => {
                let options: Vec<&str> = result.keys().map(String::as_str).collect();
                self.error(
                    "unknown_result",
                    format!("The operation doesn't return `{name}`."),
                    name_fix(name, options),
                )
            }
        }
    }

    fn follow(&mut self, base: &Ty, name: &str) -> Ty {
        match base {
            Ty::Rec(t) => {
                let t = t.clone();
                self.access(&t, name)
            }
            Ty::List(inner) => match self.follow(inner, name) {
                Ty::List(flat) => Ty::List(flat),
                Ty::Any => Ty::Any,
                other => Ty::List(Box::new(other)),
            },
            Ty::Any | Ty::Null => Ty::Any,
            other => self.error(
                "not_a_record",
                format!("Can't read `{name}` from {}.", other.describe()),
                "Only records have members. Check the path.",
            ),
        }
    }

    fn access(&mut self, ty: &str, name: &str) -> Ty {
        match self.checker.member(ty, name) {
            Mem::Property(t) => {
                // That includes `source_missing`, because it says whether a record exists.
                self.reads.push(Read::Member { ty: ty.to_string(), name: name.to_string() });
                if t == Ty::Text {
                    self.used_text = true;
                }
                t
            }
            Mem::One(target) => {
                self.reads.push(Read::Member { ty: ty.to_string(), name: name.to_string() });
                Ty::Rec(target)
            }
            Mem::Many(target) => {
                self.reads.push(Read::Member { ty: ty.to_string(), name: name.to_string() });
                Ty::List(Box::new(Ty::Rec(target)))
            }
            Mem::Function(t, false) => {
                self.reads.push(Read::Member { ty: ty.to_string(), name: name.to_string() });
                t
            }
            Mem::Function(_, true) => self.error(
                "metric_in_expression",
                format!("`{name}` is a metric with `over: set`, so an expression can't use it."),
                "Write a record function, or use the metric through a query.",
            ),
            Mem::RuleOrAction => self.error(
                "rule_in_expression",
                format!("`{name}` is a rule or action, and expressions can't name those."),
                "Put the shared logic in a function, and use that.",
            ),
            Mem::Missing => {
                let options = self.checker.member_names(ty);
                self.error(
                    "unknown_member",
                    format!("{ty} has no member `{name}`."),
                    name_fix(name, options.iter().map(String::as_str)),
                )
            }
        }
    }

    fn lambda(&mut self, recv: &Ty, args: &[Expr], method: &str) -> Option<Ty> {
        let item = match recv {
            Ty::List(inner) => (**inner).clone(),
            Ty::Any | Ty::Null => Ty::Any,
            other => {
                self.error("type_error", format!("`{method}` needs a list, not {}.", other.describe()), "Use a list.");
                Ty::Any
            }
        };
        let [Expr::Ident(var), body] = args else {
            self.error("wrong_arguments", format!("`{method}` takes a name and an expression."), format!("Write `.{method}(x, ...)`."));
            return None;
        };
        self.locals.push((var.clone(), item));
        let t = self.expr(body);
        self.locals.pop();
        Some(t)
    }

    fn method(&mut self, recv: &Expr, name: &str, args: &[Expr]) -> Ty {
        let base = self.expr(recv);
        match name {
            "map" => match self.lambda(&base, args, name) {
                Some(t) => match t {
                    Ty::List(inner) => Ty::List(inner),
                    other => Ty::List(Box::new(other)),
                },
                None => Ty::Any,
            },
            "filter" | "exists" | "all" => {
                if let Some(t) = self.lambda(&base, args, name)
                    && t != Ty::Bool
                    && !t.open()
                {
                    self.error(
                        "type_error",
                        format!("`{name}` needs a boolean condition, not {}.", t.describe()),
                        "Use a condition that gives true or false.",
                    );
                }
                if name == "filter" { base } else { Ty::Bool }
            }
            "contains" | "startsWith" | "endsWith" | "matches" => {
                if !base.is_string() && !base.open() {
                    self.error("type_error", format!("`{name}` needs a string, not {}.", base.describe()), "Use a string.");
                }
                self.require_args(name, args, &[Ty::Str]);
                Ty::Bool
            }
            "size" => Ty::Int,
            _ => self.error(
                "unknown_method",
                format!("`.{name}()` isn't available."),
                name_fix(name, ["map", "filter", "exists", "all", "size", "contains", "startsWith", "endsWith", "matches"]),
            ),
        }
    }

    fn require_args(&mut self, name: &str, args: &[Expr], want: &[Ty]) -> Vec<Ty> {
        let got: Vec<Ty> = args.iter().map(|a| self.expr(a)).collect();
        if got.len() != want.len() {
            self.error(
                "wrong_arguments",
                format!("`{name}` takes {} argument(s), not {}.", want.len(), got.len()),
                "Check the function table in section 5 of the spec.",
            );
            return got;
        }
        for (g, w) in got.iter().zip(want) {
            if !assignable(g, w) {
                self.error(
                    "type_error",
                    format!("`{name}` needs {} here, not {}.", w.describe(), g.describe()),
                    "Check the function table in section 5 of the spec.",
                );
            }
        }
        got
    }

    fn call(&mut self, name: &str, args: &[Expr]) -> Ty {
        match name {
            "today" => {
                self.require_args(name, args, &[]);
                Ty::Date
            }
            "now" => {
                self.require_args(name, args, &[]);
                Ty::Timestamp
            }
            // A date from text, or the UTC day of a timestamp.
            "date" => {
                let got: Vec<Ty> = args.iter().map(|a| self.expr(a)).collect();
                if got.len() != 1 || !(got[0] == Ty::Str || got[0].is_day() || got[0].open()) {
                    self.error("wrong_arguments", "`date` takes text such as \"2026-07-01\", or a timestamp.", "Write `date(\"2026-07-01\")` or `date(happened_at)`.");
                }
                Ty::Date
            }
            // The first day of the month or year a date falls in, so records can be grouped by it.
            "month" | "year" => {
                let got: Vec<Ty> = args.iter().map(|a| self.expr(a)).collect();
                if got.len() != 1 || !(got[0].is_day() || got[0].open()) {
                    self.error("wrong_arguments", format!("`{name}` takes one date or timestamp."), format!("Write `{name}(d)`."));
                }
                Ty::Date
            }
            "money" => {
                self.require_args(name, args, &[Ty::Dec, Ty::Str]);
                Ty::Money
            }
            "record" => {
                self.require_args(name, args, &[Ty::Str]);
                match args.first() {
                    Some(Expr::Str(s)) => match s.split_once('/') {
                        Some((t, _)) if self.checker.type_exists(t) => Ty::Rec(t.to_string()),
                        _ => self.error(
                            "bad_record",
                            format!("`record(\"{s}\")` doesn't name a record of a known type."),
                            "Write `record(\"Type/id\")`.",
                        ),
                    },
                    _ => Ty::Any,
                }
            }
            "days_between" => {
                let got: Vec<Ty> = args.iter().map(|a| self.expr(a)).collect();
                if got.len() != 2 || got.iter().any(|t| !t.is_day() && !t.open()) {
                    self.error(
                        "wrong_arguments",
                        "`days_between` takes two dates or timestamps.",
                        "Write `days_between(a, b)`.",
                    );
                }
                Ty::Int
            }
            "add_days" => {
                let got: Vec<Ty> = args.iter().map(|a| self.expr(a)).collect();
                let ok = got.len() == 2 && (got[0].is_day() || got[0].open()) && (got[1] == Ty::Int || got[1].open());
                if !ok {
                    self.error("wrong_arguments", "`add_days` takes a date and a whole number of days.", "Write `add_days(d, n)`.");
                }
                Ty::Date
            }
            "min" | "max" => self.min_max(name, args),
            "sum" => {
                let item = self.list_item(name, args);
                if item.is_number() || item == Ty::Money || item.open() {
                    item
                } else {
                    self.error("type_error", format!("`sum` needs numbers or money, not {}.", item.describe()), "Use a list of numbers or money.")
                }
            }
            "avg" => {
                let item = self.list_item(name, args);
                if !item.is_number() && !item.open() {
                    self.error("type_error", format!("`avg` needs numbers, not {}.", item.describe()), "Use a list of numbers.");
                }
                Ty::Dec
            }
            "count" | "size" => {
                self.list_item(name, args);
                Ty::Int
            }
            "distinct" => {
                let item = self.list_item(name, args);
                Ty::List(Box::new(item))
            }
            "round" => {
                let got: Vec<Ty> = args.iter().map(|a| self.expr(a)).collect();
                let ok = got.len() == 2 && (got[0].is_number() || got[0].open()) && (got[1] == Ty::Int || got[1].open());
                if !ok {
                    self.error("wrong_arguments", "`round` takes a number and a whole number of digits.", "Write `round(x, 2)`.");
                }
                Ty::Dec
            }
            "previous" => self.previous(args),
            "reachable" => self.reachable(args),
            // A real model wrote `is_open()`, and needs telling that a member has no brackets.
            _ if args.is_empty() && self.scope.ty.is_some_and(|t| self.checker.member_names(t).iter().any(|m| m == name)) => self.error(
                "unknown_function",
                format!("`{name}` is a member of this record, not a function to call."),
                format!("Write `{name}`, with no brackets. Properties and functions are all named that way."),
            ),
            _ => self.error(
                "unknown_function",
                format!("`{name}()` isn't a function the language has."),
                name_fix(
                    name,
                    [
                        "today", "now", "date", "month", "year", "money", "record", "days_between", "add_days", "min", "max",
                        "sum", "avg", "count", "distinct", "round", "size", "reachable",
                    ],
                ),
            ),
        }
    }

    fn previous(&mut self, args: &[Expr]) -> Ty {
        if !self.scope.previous {
            return self.error("previous_outside_undo", "`previous` only exists in an `undo`.", "Remove it, or move it into `undo.with`.");
        }
        match args {
            [Expr::Ident(p)] => self.ident(p),
            _ => self.error("wrong_arguments", "`previous` takes one property name.", "Write `previous(property)`."),
        }
    }

    /// `reachable(step, n)`: the records of this record's type that `step` leads to, in one to `n` steps. `step` is
    /// a member of this record, named bare, that gives one record or a list of records of the same type.
    fn reachable(&mut self, args: &[Expr]) -> Ty {
        let fix = format!("Write `reachable(step, n)`, where `step` is a link or function of this record that leads to records of its own type, and `n` is a whole number from 1 to {MOST_REACHABLE_STEPS}.");
        let Some(ty) = self.scope.ty.map(str::to_string) else {
            return self.error("no_record", "`reachable` starts from this record, and there's no record here.", "Remove `reachable`, or give the action a target.");
        };
        if self.scope.records {
            return self.error(
                "no_record",
                "`reachable` starts from this record, and a set function has none.",
                "Write a record function that uses `reachable`, and name that function in the set function, as in `records.filter(r, r.that_function)`.",
            );
        }
        let [Expr::Ident(step), depth] = args else {
            return self.error("wrong_arguments", "`reachable` takes the name of a step and a number of steps.", fix);
        };
        if self.locals.iter().any(|(n, _)| n == step) || matches!(step.as_str(), "this" | "records" | "params" | "result") {
            return self.error("wrong_arguments", format!("`{step}` isn't a member of this record, so `reachable` can't step through it."), fix);
        }
        match depth {
            Expr::Int(n) if (1..=MOST_REACHABLE_STEPS as i64).contains(n) => {}
            _ => {
                return self.error(
                    "reachable_steps",
                    format!("`reachable` needs a whole number of steps from 1 to {MOST_REACHABLE_STEPS}, written as a number."),
                    fix,
                );
            }
        }
        let leads_to = self.access(&ty, step);
        let same = match &leads_to {
            Ty::Rec(t) => t == &ty,
            Ty::List(inner) => matches!(&**inner, Ty::Rec(t) if t == &ty),
            Ty::Any => return Ty::Any,
            _ => false,
        };
        if !same {
            return self.error(
                "reachable_step",
                format!("`{step}` gives {}, but `reachable` steps from {ty} to {ty}.", leads_to.describe()),
                fix,
            );
        }
        Ty::List(Box::new(Ty::Rec(ty)))
    }

    fn list_item(&mut self, name: &str, args: &[Expr]) -> Ty {
        let [arg] = args else {
            self.error("wrong_arguments", format!("`{name}` takes one list."), format!("Write `{name}(list)`."));
            return Ty::Any;
        };
        match self.expr(arg) {
            Ty::List(inner) => *inner,
            Ty::Any | Ty::Null => Ty::Any,
            other => self.error("type_error", format!("`{name}` needs a list, not {}.", other.describe()), "Use a list."),
        }
    }

    fn min_max(&mut self, name: &str, args: &[Expr]) -> Ty {
        let comparable = |t: &Ty| t.is_number() || t.is_day() || *t == Ty::Money || t.open();
        match args.len() {
            1 => {
                let item = self.list_item(name, args);
                if comparable(&item) {
                    item
                } else {
                    self.error("type_error", format!("`{name}` can't compare {}.", item.describe()), "Use numbers, dates or money.")
                }
            }
            2 => {
                let a = self.expr(&args[0]);
                let b = self.expr(&args[1]);
                if !comparable(&a) || !comparable(&b) {
                    return self.error("type_error", format!("`{name}` can't compare {} and {}.", a.describe(), b.describe()), "Use numbers, dates or money.");
                }
                match (a, b) {
                    (Ty::Int, Ty::Dec) | (Ty::Dec, Ty::Int) => Ty::Dec,
                    (a, b) => self.unify(a, b),
                }
            }
            n => self.error(
                "wrong_arguments",
                format!("`{name}` takes one list or two values, not {n} arguments."),
                format!("Write `{name}(a, b)` or `{name}(list)`."),
            ),
        }
    }

    fn check_enum_literal(&mut self, ty: &Ty, other: &Expr) {
        if let (Ty::Enum(values), Expr::Str(s)) = (ty, other)
            && !values.contains(s)
        {
            self.error(
                "unknown_enum_value",
                format!("'{s}' isn't one of this enum's values."),
                name_fix(s, values.iter().map(String::as_str)),
            );
        }
    }

    fn comparable(&mut self, op: BinaryOp, a: &Ty, b: &Ty) {
        if (*a == Ty::Place && !b.open()) || (*b == Ty::Place && !a.open()) {
            self.error(
                "type_error",
                format!("`{}` can't compare {} and {}.", op.symbol(), a.describe(), b.describe()),
                "A place is only compared with null, as in `position != null`. Where it is goes on a map, not into logic.",
            );
            return;
        }
        let fine = a.open()
            || b.open()
            || (a.is_number() && b.is_number())
            || (a.is_day() && b.is_day())
            || (a.is_string() && b.is_string())
            || a == b;
        if !fine {
            self.error(
                "type_error",
                format!("`{}` can't compare {} and {}.", op.symbol(), a.describe(), b.describe()),
                "Compare values of the same kind.",
            );
        }
    }

    fn binary(&mut self, op: BinaryOp, l: &Expr, r: &Expr) -> Ty {
        let a = self.expr(l);
        let b = self.expr(r);
        match op {
            BinaryOp::Or | BinaryOp::And => {
                for t in [&a, &b] {
                    if *t != Ty::Bool && !t.open() {
                        self.error(
                            "type_error",
                            format!("`{}` needs booleans, not {}.", op.symbol(), t.describe()),
                            "Use a condition that gives true or false.",
                        );
                    }
                }
                Ty::Bool
            }
            BinaryOp::Eq | BinaryOp::Ne => {
                self.check_enum_literal(&a, r);
                self.check_enum_literal(&b, l);
                self.comparable(op, &a, &b);
                Ty::Bool
            }
            BinaryOp::Lt | BinaryOp::Le | BinaryOp::Gt | BinaryOp::Ge => {
                let ordered = |t: &Ty| matches!(t, Ty::Int | Ty::Dec | Ty::Date | Ty::Timestamp | Ty::Money | Ty::Str | Ty::Any | Ty::Null);
                if !ordered(&a) || !ordered(&b) {
                    self.error(
                        "type_error",
                        format!("`{}` can't order {} and {}.", op.symbol(), a.describe(), b.describe()),
                        "Use numbers, dates, money or strings.",
                    );
                } else {
                    self.comparable(op, &a, &b);
                }
                Ty::Bool
            }
            BinaryOp::In => {
                match &b {
                    Ty::List(item) => {
                        self.comparable(op, &a, item);
                        if let Expr::List(items) = r {
                            for x in items {
                                self.check_enum_literal(&a, x);
                            }
                        }
                    }
                    Ty::Any | Ty::Null => {}
                    other => {
                        self.error("type_error", format!("`in` needs a list, not {}.", other.describe()), "Use a list.");
                    }
                }
                Ty::Bool
            }
            BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div | BinaryOp::Rem => self.arithmetic(op, a, b),
        }
    }

    fn arithmetic(&mut self, op: BinaryOp, a: Ty, b: Ty) -> Ty {
        if a.open() || b.open() {
            return match (&a, &b, op) {
                (_, _, BinaryOp::Div) if a != Ty::Money && b != Ty::Money => Ty::Dec,
                (Ty::Money, _, _) | (_, Ty::Money, _) => Ty::Money,
                _ => Ty::Any,
            };
        }
        match (&a, &b, op) {
            (x, y, BinaryOp::Div) if x.is_number() && y.is_number() => Ty::Dec,
            (Ty::Int, Ty::Int, _) => Ty::Int,
            (x, y, BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Rem) if x.is_number() && y.is_number() => Ty::Dec,
            (Ty::Str, Ty::Str, BinaryOp::Add) => Ty::Str,
            (Ty::Money, Ty::Money, BinaryOp::Add | BinaryOp::Sub) => Ty::Money,
            (Ty::Money, Ty::Money, BinaryOp::Div) => Ty::Dec,
            (Ty::Money, y, BinaryOp::Mul | BinaryOp::Div) if y.is_number() => Ty::Money,
            (x, Ty::Money, BinaryOp::Mul) if x.is_number() => Ty::Money,
            (x, y, BinaryOp::Sub) if x.is_day() && y.is_day() => self.error(
                "type_error",
                "Dates can't be subtracted.",
                "Use `days_between(a, b)`.",
            ),
            (x, y, BinaryOp::Add | BinaryOp::Sub) if x.is_day() || y.is_day() => self.error(
                "type_error",
                "Days can't be added to a date with `+` or `-`.",
                "Use `add_days(d, n)`.",
            ),
            _ => self.error(
                "type_error",
                format!("`{}` can't work with {} and {}.", op.symbol(), a.describe(), b.describe()),
                "Check the types on both sides.",
            ),
        }
    }
}
