//! Filters, sorts and groups on Sepia's own things, written in the same CEL as for a model's types. A model's types are
//! translated to SQL; Sepia's own things are read through the guard first, so a filter only ever runs on values the
//! reader may already see, here, in memory. It takes the part of CEL a person's clicks in Explore and a model's
//! questions need: comparisons, `&&`, `||`, `!`, `in`, `contains`, dates and times, `count` of a link, and
//! `record("Type/id")`. Anything else is refused, saying what it takes.

use crate::engine::Refusal;
use sepia_ontology::cel::{self, BinaryOp, Expr, UnaryOp};
use serde_json::Value;
use std::cmp::Ordering;

/// A value a condition works with.
#[derive(Clone, Debug, PartialEq)]
pub enum Ev {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    /// Days since 1970-01-01.
    Date(i64),
    /// Days since 1970-01-01, and seconds into that day, in UTC.
    Time(i64, f64),
    /// A record's address, `Type/id`.
    Rec(String),
    List(Vec<Ev>),
}

/// What a name in a condition is, so it can be checked before anything runs.
pub enum Name {
    /// A value.
    Value,
    /// A `many` link, which only `count` takes.
    Many,
    /// A `one` link to a record.
    One,
}

/// What a condition may name and read for one type, and the time it runs at.
pub trait Scope {
    fn name(&self, name: &str) -> Option<Name>;
    /// Why this name can't be used to filter, sort or group, if it can't.
    fn refused(&self, name: &str) -> Option<String>;
    /// The value of a name on the record being looked at.
    fn value(&self, name: &str) -> Ev;
    /// How many records a `many` link holds that the reader may see.
    fn count(&self, name: &str) -> Ev;
    fn today(&self) -> i64;
    fn now(&self) -> (i64, f64);
}

fn refusal(message: impl Into<String>) -> Refusal {
    Refusal::new(
        "cant_filter",
        message,
        "Sepia's own things take comparisons, &&, ||, !, in, contains, startsWith, endsWith, date(), today(), now(), month(), year(), add_days(), days_between(), count(link) and record(\"Type/id\").",
    )
}

/// Parses an expression and checks every name and function in it, before it runs on anything.
pub fn parse(source: &str, scope: &dyn Scope, what: &str) -> Result<Expr, Refusal> {
    if let Some(why) = sepia_query::too_big(source) {
        return Err(crate::engine::too_big(why));
    }
    let expr = cel::parse(source).map_err(|e| Refusal::new("cel_parse", format!("That doesn't parse: {}, at character {}.", e.message, e.position + 1), "Check its syntax."))?;
    check(&expr, scope, what)?;
    Ok(expr)
}

fn check(expr: &Expr, scope: &dyn Scope, what: &str) -> Result<(), Refusal> {
    match expr {
        Expr::Null | Expr::Bool(_) | Expr::Int(_) | Expr::Dec(_) | Expr::Str(_) => Ok(()),
        Expr::List(items) => items.iter().try_for_each(|i| check(i, scope, what)),
        Expr::Ident(name) => {
            match scope.name(name) {
                None => return Err(Refusal::new("unknown_member", format!("There's nothing called `{name}` on this type."), "Use the names `catalog` or `search_model` gives for it.")),
                Some(Name::Many) => return Err(refusal(format!("`{name}` is a list of records, so only `count({name})` can be used."))),
                _ => {}
            }
            if let Some(why) = scope.refused(name) {
                return Err(Refusal::new("not_cleared", format!("You can't {what} by `{name}`: {why}"), "Leave it out. Don't try to work around this."));
            }
            Ok(())
        }
        Expr::Member(_, name) => Err(refusal(format!("`.{name}` follows a link, which Sepia's own things can't do in a condition. Follow the link with `via`, or use `count`."))),
        Expr::Call(name, args) => {
            if name == "count" || name == "size" {
                return match args.as_slice() {
                    [Expr::Ident(link)] if matches!(scope.name(link), Some(Name::Many)) => Ok(()),
                    _ => Err(refusal(format!("`{name}` takes one of the type's `many` links."))),
                };
            }
            if name == "record" {
                return match args.as_slice() {
                    [Expr::Str(s)] if s.contains('/') => Ok(()),
                    _ => Err(refusal("`record` takes \"Type/id\".")),
                };
            }
            if !["date", "today", "now", "month", "year", "add_days", "days_between"].contains(&name.as_str()) {
                return Err(refusal(format!("`{name}` can't be used on Sepia's own things.")));
            }
            args.iter().try_for_each(|a| check(a, scope, what))
        }
        Expr::Method(recv, name, args) => {
            if !["contains", "startsWith", "endsWith"].contains(&name.as_str()) {
                return Err(refusal(format!("`.{name}()` can't be used on Sepia's own things.")));
            }
            check(recv, scope, what)?;
            args.iter().try_for_each(|a| check(a, scope, what))
        }
        Expr::Unary(_, x) => check(x, scope, what),
        Expr::Binary(_, a, b) => {
            check(a, scope, what)?;
            check(b, scope, what)
        }
        Expr::Ternary(c, a, b) => {
            check(c, scope, what)?;
            check(a, scope, what)?;
            check(b, scope, what)
        }
    }
}

/// Whether a record passes a condition. Anything that doesn't work out to true, including a comparison with an empty
/// value, doesn't pass, the same as a model's types.
pub fn holds(expr: &Expr, scope: &dyn Scope) -> bool {
    eval(expr, scope) == Ev::Bool(true)
}

pub fn eval(expr: &Expr, scope: &dyn Scope) -> Ev {
    match expr {
        Expr::Null => Ev::Null,
        Expr::Bool(b) => Ev::Bool(*b),
        Expr::Int(n) => Ev::Num(*n as f64),
        Expr::Dec(n) => Ev::Num(*n),
        Expr::Str(s) => Ev::Str(s.clone()),
        Expr::List(items) => Ev::List(items.iter().map(|i| eval(i, scope)).collect()),
        Expr::Ident(name) => scope.value(name),
        Expr::Member(..) => Ev::Null,
        Expr::Call(name, args) => call(name, args, scope),
        Expr::Method(recv, name, args) => {
            let (Ev::Str(s), Some(Ev::Str(t))) = (eval(recv, scope), args.first().map(|a| eval(a, scope))) else { return Ev::Null };
            Ev::Bool(match name.as_str() {
                "contains" => s.contains(&t),
                "startsWith" => s.starts_with(&t),
                _ => s.ends_with(&t),
            })
        }
        Expr::Unary(UnaryOp::Not, x) => match eval(x, scope) {
            Ev::Bool(b) => Ev::Bool(!b),
            _ => Ev::Null,
        },
        Expr::Unary(UnaryOp::Neg, x) => match eval(x, scope) {
            Ev::Num(n) => Ev::Num(-n),
            _ => Ev::Null,
        },
        Expr::Ternary(c, a, b) => match eval(c, scope) {
            Ev::Bool(true) => eval(a, scope),
            Ev::Bool(false) => eval(b, scope),
            _ => Ev::Null,
        },
        Expr::Binary(op, a, b) => binary(*op, a, b, scope),
    }
}

fn call(name: &str, args: &[Expr], scope: &dyn Scope) -> Ev {
    let arg = |i: usize| args.get(i).map(|a| eval(a, scope)).unwrap_or(Ev::Null);
    match name {
        "today" => Ev::Date(scope.today()),
        "now" => {
            let (d, s) = scope.now();
            Ev::Time(d, s)
        }
        "date" => match arg(0) {
            Ev::Str(s) => parse_date(&s).map(Ev::Date).unwrap_or(Ev::Null),
            Ev::Date(d) | Ev::Time(d, _) => Ev::Date(d),
            _ => Ev::Null,
        },
        "month" | "year" => match arg(0) {
            Ev::Date(d) | Ev::Time(d, _) => {
                let (y, m, _) = civil(d);
                Ev::Date(if name == "month" { days(y, m, 1) } else { days(y, 1, 1) })
            }
            _ => Ev::Null,
        },
        "add_days" => match (arg(0), arg(1)) {
            (Ev::Date(d) | Ev::Time(d, _), Ev::Num(n)) => Ev::Date(d + n as i64),
            _ => Ev::Null,
        },
        "days_between" => match (arg(0), arg(1)) {
            (Ev::Date(a) | Ev::Time(a, _), Ev::Date(b) | Ev::Time(b, _)) => Ev::Num((b - a) as f64),
            _ => Ev::Null,
        },
        "record" => match args.first() {
            Some(Expr::Str(s)) => Ev::Rec(s.clone()),
            _ => Ev::Null,
        },
        "count" | "size" => match args.first() {
            Some(Expr::Ident(link)) => scope.count(link),
            _ => Ev::Null,
        },
        _ => Ev::Null,
    }
}

fn binary(op: BinaryOp, a: &Expr, b: &Expr, scope: &dyn Scope) -> Ev {
    match op {
        // Like SQL: false and anything is false, true or anything is true, and otherwise empty stays empty.
        BinaryOp::And => match (eval(a, scope), eval(b, scope)) {
            (Ev::Bool(false), _) | (_, Ev::Bool(false)) => Ev::Bool(false),
            (Ev::Bool(true), Ev::Bool(true)) => Ev::Bool(true),
            _ => Ev::Null,
        },
        BinaryOp::Or => match (eval(a, scope), eval(b, scope)) {
            (Ev::Bool(true), _) | (_, Ev::Bool(true)) => Ev::Bool(true),
            (Ev::Bool(false), Ev::Bool(false)) => Ev::Bool(false),
            _ => Ev::Null,
        },
        BinaryOp::In => match (eval(a, scope), eval(b, scope)) {
            (Ev::Null, _) => Ev::Null,
            (x, Ev::List(items)) => Ev::Bool(items.iter().any(|i| same(&x, i))),
            _ => Ev::Null,
        },
        BinaryOp::Eq | BinaryOp::Ne => {
            let (x, y) = (eval(a, scope), eval(b, scope));
            // Comparing with null asks whether there's a value, the way a model's types do.
            let equal = match (&x, &y) {
                (Ev::Null, Ev::Null) => true,
                (Ev::Null, _) | (_, Ev::Null) => false,
                _ => same(&x, &y),
            };
            Ev::Bool(if op == BinaryOp::Eq { equal } else { !equal })
        }
        BinaryOp::Lt | BinaryOp::Le | BinaryOp::Gt | BinaryOp::Ge => {
            let Some(order) = compare(&eval(a, scope), &eval(b, scope)) else { return Ev::Null };
            Ev::Bool(match op {
                BinaryOp::Lt => order == Ordering::Less,
                BinaryOp::Le => order != Ordering::Greater,
                BinaryOp::Gt => order == Ordering::Greater,
                _ => order != Ordering::Less,
            })
        }
        BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div | BinaryOp::Rem => match (eval(a, scope), eval(b, scope)) {
            (Ev::Num(x), Ev::Num(y)) => Ev::Num(match op {
                BinaryOp::Add => x + y,
                BinaryOp::Sub => x - y,
                BinaryOp::Mul => x * y,
                BinaryOp::Div if y != 0.0 => x / y,
                BinaryOp::Rem if y != 0.0 => x % y,
                _ => return Ev::Null,
            }),
            _ => Ev::Null,
        },
    }
}

fn same(x: &Ev, y: &Ev) -> bool {
    compare(x, y) == Some(Ordering::Equal)
}

/// How two values compare, if they can be. A date and a time compare as the date's midnight.
pub fn compare(x: &Ev, y: &Ev) -> Option<Ordering> {
    match (x, y) {
        (Ev::Num(a), Ev::Num(b)) => a.partial_cmp(b),
        (Ev::Str(a), Ev::Str(b)) | (Ev::Rec(a), Ev::Rec(b)) => Some(a.cmp(b)),
        (Ev::Bool(a), Ev::Bool(b)) => Some(a.cmp(b)),
        (Ev::Date(a), Ev::Date(b)) => Some(a.cmp(b)),
        (Ev::Date(a), Ev::Time(b, s)) => Some((*a, 0.0).partial_cmp(&(*b, *s))?),
        (Ev::Time(a, s), Ev::Date(b)) => Some((*a, *s).partial_cmp(&(*b, 0.0))?),
        (Ev::Time(a, s), Ev::Time(b, t)) => Some((*a, *s).partial_cmp(&(*b, *t))?),
        _ => None,
    }
}

/// A value as the store gives it, read as the type it's declared as.
pub fn from_json(value: &Value, ty: &str) -> Ev {
    match value {
        Value::Null => Ev::Null,
        Value::Bool(b) => Ev::Bool(*b),
        Value::Number(n) => n.as_f64().map(Ev::Num).unwrap_or(Ev::Null),
        Value::String(s) => match ty {
            "date" => parse_date(s).map(Ev::Date).unwrap_or(Ev::Null),
            "timestamp" => parse_time(s).map(|(d, t)| Ev::Time(d, t)).unwrap_or(Ev::Null),
            _ => Ev::Str(s.clone()),
        },
        // Anything withheld, or written by someone, can't be compared, so it never passes a condition.
        _ => Ev::Null,
    }
}

/// Days since 1970-01-01 for a civil date, from Howard Hinnant's algorithm.
pub fn days(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

/// The civil date of a day since 1970-01-01.
pub fn civil(z: i64) -> (i64, i64, i64) {
    let z = z + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

pub fn date_text(day: i64) -> String {
    let (y, m, d) = civil(day);
    format!("{y:04}-{m:02}-{d:02}")
}

pub fn parse_date(s: &str) -> Option<i64> {
    let s = s.get(..10)?;
    let mut parts = s.split('-');
    let (y, m, d) = (parts.next()?.parse().ok()?, parts.next()?.parse().ok()?, parts.next()?.parse().ok()?);
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    Some(days(y, m, d))
}

/// A time as the store writes it in UTC, such as `2026-11-23 10:15:30.5+00`.
pub fn parse_time(s: &str) -> Option<(i64, f64)> {
    let day = parse_date(s)?;
    let clock = s.get(11..).unwrap_or("");
    let clock = clock.split(['+', 'Z']).next().unwrap_or("");
    let mut parts = clock.split(':');
    let h: f64 = parts.next().and_then(|p| p.parse().ok()).unwrap_or(0.0);
    let m: f64 = parts.next().and_then(|p| p.parse().ok()).unwrap_or(0.0);
    let sec: f64 = parts.next().and_then(|p| p.parse().ok()).unwrap_or(0.0);
    Some((day, h * 3600.0 + m * 60.0 + sec))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct One;
    impl Scope for One {
        fn name(&self, name: &str) -> Option<Name> {
            match name {
                "action" | "note" => Some(Name::Value),
                "at" => Some(Name::Value),
                "decisions" => Some(Name::Many),
                _ => None,
            }
        }
        fn refused(&self, name: &str) -> Option<String> {
            (name == "note").then(|| "it's written by someone".to_string())
        }
        fn value(&self, name: &str) -> Ev {
            match name {
                "action" => Ev::Str("remind".into()),
                "at" => from_json(&Value::String("2026-11-05 09:00:00+00".into()), "timestamp"),
                _ => Ev::Null,
            }
        }
        fn count(&self, _: &str) -> Ev {
            Ev::Num(3.0)
        }
        fn today(&self) -> i64 {
            parse_date("2026-11-23").unwrap()
        }
        fn now(&self) -> (i64, f64) {
            (self.today(), 0.0)
        }
    }

    fn run(source: &str) -> bool {
        holds(&parse(source, &One, "filter").unwrap(), &One)
    }

    #[test]
    fn what_explore_writes_works() {
        assert!(run("action == \"remind\" && month(at) == month(today())"));
        assert!(run("at >= add_days(today(), -30)"));
        assert!(run("at >= date(\"2026-11-01\") && at < date(\"2026-12-01\")"));
        assert!(!run("at > date(\"2026-11-05\") && at < date(\"2026-11-05\")"));
        assert!(run("(action == \"x\" || action == \"remind\")"));
        assert!(run("action in [\"remind\", \"call\"] && count(decisions) == 3"));
        assert!(run("action != null && action.contains(\"emi\")"));
    }

    #[test]
    fn what_cant_be_used_is_refused_before_anything_runs() {
        assert_eq!(parse("note.contains(\"x\")", &One, "filter").unwrap_err().code, "not_cleared");
        assert_eq!(parse("record.title == \"x\"", &One, "filter").unwrap_err().code, "cant_filter");
        assert_eq!(parse("decisions == 1", &One, "filter").unwrap_err().code, "cant_filter");
        assert_eq!(parse("nothing == 1", &One, "filter").unwrap_err().code, "unknown_member");
        assert_eq!(parse("lower(action) == \"x\"", &One, "filter").unwrap_err().code, "cant_filter");
    }

    #[test]
    fn days_go_both_ways() {
        for day in [-1000, 0, 1, 20000, 20415, 30000] {
            let (y, m, d) = civil(day);
            assert_eq!(days(y, m, d), day);
        }
        assert_eq!(date_text(parse_date("2026-02-28").unwrap() + 1), "2026-03-01");
    }
}
