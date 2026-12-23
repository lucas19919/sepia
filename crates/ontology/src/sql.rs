//! Translates CEL into SQL that works in both DuckDB and Postgres, for conditions on one record. The
//! spec's null rules were written to match SQL's, so `&&`, `||` and comparisons carry over directly.
//! Anything that follows a link, or that needs money's two columns, isn't translated yet, and says so.

use crate::cel::{self, BinaryOp, Expr, UnaryOp};
use crate::model::{ObjectType, Ontology};

/// Translates `text` for records of type `ty`. `column` gives the SQL for a property on this record.
pub fn translate(ont: &Ontology, ty: &str, text: &str, column: &dyn Fn(&str) -> String) -> Result<String, String> {
    let t = ont.object_types.get(ty).ok_or_else(|| format!("{ty} isn't an object type"))?;
    let expr = cel::parse(text).map_err(|e| e.message)?;
    Translator { t, column, depth: 0 }.expr(&expr)
}

struct Translator<'a> {
    t: &'a ObjectType,
    column: &'a dyn Fn(&str) -> String,
    depth: usize,
}

fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

fn is_text(e: &Expr) -> bool {
    matches!(e, Expr::Str(_))
}

impl Translator<'_> {
    fn ident(&self, name: &str) -> Result<String, String> {
        if name == "source_missing" {
            return Ok((self.column)("_source_missing"));
        }
        if let Some(p) = self.t.properties.get(name) {
            return match p.ty.as_str() {
                "money" => Err(format!("`{name}` is money, which has two columns")),
                "list" => Err(format!("`{name}` is a list")),
                _ => Ok((self.column)(name)),
            };
        }
        if let Some(f) = self.t.functions.get(name) {
            if f.over == "set" {
                return Err(format!("`{name}` is a metric"));
            }
            if self.depth > 16 {
                return Err("functions nest too deeply".to_string());
            }
            let body = cel::parse(&f.expression).map_err(|e| e.message)?;
            return Translator { t: self.t, column: self.column, depth: self.depth + 1 }.expr(&body);
        }
        Err(format!("`{name}` follows a link"))
    }

    fn expr(&self, e: &Expr) -> Result<String, String> {
        match e {
            Expr::Null => Ok("NULL".to_string()),
            Expr::Bool(b) => Ok(if *b { "TRUE" } else { "FALSE" }.to_string()),
            Expr::Int(n) => Ok(n.to_string()),
            Expr::Dec(n) => Ok(format!("{n:?}")),
            Expr::Str(s) => Ok(quote(s)),
            Expr::Ident(name) => self.ident(name),
            Expr::Unary(UnaryOp::Not, x) => Ok(format!("(NOT {})", self.expr(x)?)),
            Expr::Unary(UnaryOp::Neg, x) => Ok(format!("(-{})", self.expr(x)?)),
            Expr::Ternary(c, a, b) => {
                // SQL's CASE takes the ELSE branch on null, which is what the spec says a ternary does.
                Ok(format!("(CASE WHEN {} THEN {} ELSE {} END)", self.expr(c)?, self.expr(a)?, self.expr(b)?))
            }
            Expr::Binary(op, l, r) => self.binary(*op, l, r),
            Expr::Call(name, args) => self.call(name, args),
            Expr::Member(_, name) => Err(format!("`{name}` follows a link")),
            Expr::Method(_, name, _) => Err(format!("`.{name}()` works on a list")),
            Expr::List(_) => Err("a list needs `in`".to_string()),
        }
    }

    fn binary(&self, op: BinaryOp, l: &Expr, r: &Expr) -> Result<String, String> {
        if matches!(op, BinaryOp::Eq | BinaryOp::Ne) {
            let test = if op == BinaryOp::Eq { "IS NULL" } else { "IS NOT NULL" };
            if matches!(r, Expr::Null) {
                return Ok(format!("({} {test})", self.expr(l)?));
            }
            if matches!(l, Expr::Null) {
                return Ok(format!("({} {test})", self.expr(r)?));
            }
        }
        if op == BinaryOp::In {
            let Expr::List(items) = r else { return Err("`in` needs a written-out list".to_string()) };
            let items = items.iter().map(|x| self.expr(x)).collect::<Result<Vec<_>, _>>()?;
            return Ok(format!("({} IN ({}))", self.expr(l)?, items.join(", ")));
        }
        let (a, b) = (self.expr(l)?, self.expr(r)?);
        Ok(match op {
            BinaryOp::Or => format!("({a} OR {b})"),
            BinaryOp::And => format!("({a} AND {b})"),
            BinaryOp::Eq => format!("({a} = {b})"),
            BinaryOp::Ne => format!("({a} <> {b})"),
            BinaryOp::Lt => format!("({a} < {b})"),
            BinaryOp::Le => format!("({a} <= {b})"),
            BinaryOp::Gt => format!("({a} > {b})"),
            BinaryOp::Ge => format!("({a} >= {b})"),
            BinaryOp::Add if is_text(l) || is_text(r) => format!("({a} || {b})"),
            BinaryOp::Add => format!("({a} + {b})"),
            BinaryOp::Sub => format!("({a} - {b})"),
            BinaryOp::Mul => format!("({a} * {b})"),
            // Division always gives a decimal, and dividing by zero gives null.
            BinaryOp::Div => format!("({a} * 1.0 / NULLIF({b}, 0))"),
            BinaryOp::Rem => format!("({a} % NULLIF({b}, 0))"),
            BinaryOp::In => unreachable!("handled above"),
        })
    }

    fn call(&self, name: &str, args: &[Expr]) -> Result<String, String> {
        let sql: Vec<String> = args.iter().map(|a| self.expr(a)).collect::<Result<_, _>>()?;
        match (name, sql.as_slice()) {
            ("today", []) => Ok("CURRENT_DATE".to_string()),
            ("now", []) => Ok("CURRENT_TIMESTAMP".to_string()),
            ("date", [d]) => Ok(format!("CAST({d} AS DATE)")),
            ("month", [d]) => Ok(format!("CAST(DATE_TRUNC('month', CAST({d} AS DATE)) AS DATE)")),
            ("year", [d]) => Ok(format!("CAST(DATE_TRUNC('year', CAST({d} AS DATE)) AS DATE)")),
            ("days_between", [a, b]) => Ok(format!("(CAST({b} AS DATE) - CAST({a} AS DATE))")),
            ("add_days", [d, n]) => Ok(format!("(CAST({d} AS DATE) + CAST({n} AS INTEGER))")),
            ("min", [a, b]) => Ok(format!("(CASE WHEN {a} IS NULL OR {b} IS NULL THEN NULL ELSE LEAST({a}, {b}) END)")),
            ("max", [a, b]) => Ok(format!("(CASE WHEN {a} IS NULL OR {b} IS NULL THEN NULL ELSE GREATEST({a}, {b}) END)")),
            ("round", [x, d]) => Ok(format!("ROUND({x}, {d})")),
            _ => Err(format!("`{name}` works on lists or isn't translated yet")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Function, Property};

    fn ontology() -> Ontology {
        let mut t = ObjectType::default();
        for (name, ty) in [("a", "integer"), ("b", "integer"), ("cost", "money"), ("on", "date")] {
            t.properties.insert(name.to_string(), Property { ty: ty.to_string(), ..Property::default() });
        }
        t.functions.insert(
            "total".to_string(),
            Function { expression: "a + b".to_string(), over: "record".to_string(), ..Function::default() },
        );
        let mut ont = Ontology::default();
        ont.object_types.insert("T".to_string(), t);
        ont
    }

    fn sql(text: &str) -> Result<String, String> {
        translate(&ontology(), "T", text, &|c| format!("\"{c}\""))
    }

    #[test]
    fn logic_and_null_tests() {
        assert_eq!(sql("a > 1 && b == null").unwrap(), "((\"a\" > 1) AND (\"b\" IS NULL))");
    }

    #[test]
    fn functions_inline() {
        assert_eq!(sql("total > 2").unwrap(), "((\"a\" + \"b\") > 2)");
    }

    #[test]
    fn division_is_decimal_and_safe() {
        assert_eq!(sql("a / b").unwrap(), "(\"a\" * 1.0 / NULLIF(\"b\", 0))");
    }

    #[test]
    fn dates_use_day_arithmetic() {
        assert_eq!(sql("days_between(on, today())").unwrap(), "(CAST(CURRENT_DATE AS DATE) - CAST(\"on\" AS DATE))");
    }

    #[test]
    fn months_and_years_start_on_their_first_day() {
        assert_eq!(sql("month(on)").unwrap(), "CAST(DATE_TRUNC('month', CAST(\"on\" AS DATE)) AS DATE)");
        assert_eq!(sql("year(on)").unwrap(), "CAST(DATE_TRUNC('year', CAST(\"on\" AS DATE)) AS DATE)");
    }

    #[test]
    fn strings_are_escaped() {
        assert_eq!(sql("'it''s'").is_err(), true);
        assert_eq!(sql("a in [1, 2]").unwrap(), "(\"a\" IN (1, 2))");
    }

    #[test]
    fn what_cant_be_translated_says_why() {
        assert!(sql("order.status == 'x'").unwrap_err().contains("link"));
        assert!(sql("cost > cost").unwrap_err().contains("money"));
        assert!(sql("lines.exists(l, l.a > 1)").is_err());
    }
}
