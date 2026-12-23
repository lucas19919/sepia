//! A parser for the part of CEL the language allows (spec section 5). It's written here rather than
//! taken from a library because the compiler needs the expression as written: macros unexpanded, so
//! it can type-check them against the ontology and translate them to SQL later.

#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    Null,
    Bool(bool),
    Int(i64),
    Dec(f64),
    Str(String),
    List(Vec<Expr>),
    Ident(String),
    Member(Box<Expr>, String),
    Call(String, Vec<Expr>),
    Method(Box<Expr>, String, Vec<Expr>),
    Unary(UnaryOp, Box<Expr>),
    Binary(BinaryOp, Box<Expr>, Box<Expr>),
    Ternary(Box<Expr>, Box<Expr>, Box<Expr>),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum UnaryOp {
    Not,
    Neg,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum BinaryOp {
    Or,
    And,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    In,
    Add,
    Sub,
    Mul,
    Div,
    Rem,
}

impl BinaryOp {
    pub fn symbol(self) -> &'static str {
        match self {
            BinaryOp::Or => "||",
            BinaryOp::And => "&&",
            BinaryOp::Eq => "==",
            BinaryOp::Ne => "!=",
            BinaryOp::Lt => "<",
            BinaryOp::Le => "<=",
            BinaryOp::Gt => ">",
            BinaryOp::Ge => ">=",
            BinaryOp::In => "in",
            BinaryOp::Add => "+",
            BinaryOp::Sub => "-",
            BinaryOp::Mul => "*",
            BinaryOp::Div => "/",
            BinaryOp::Rem => "%",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ParseError {
    pub position: usize,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Ident(String),
    Int(i64),
    Dec(f64),
    Str(String),
    Op(&'static str),
    End,
}

const OPERATORS: [&str; 22] = [
    "==", "!=", "<=", ">=", "&&", "||", "<", ">", "+", "-", "*", "/", "%", "!", "?", ":", ".", ",", "(", ")", "[", "]",
];

fn lex(src: &str) -> Result<Vec<(Tok, usize)>, ParseError> {
    let chars: Vec<char> = src.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            i += 1;
        } else if c.is_ascii_alphabetic() || c == '_' {
            let start = i;
            while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            out.push((Tok::Ident(chars[start..i].iter().collect()), start));
        } else if c.is_ascii_digit() {
            let start = i;
            let mut decimal = false;
            while i < chars.len()
                && (chars[i].is_ascii_digit()
                    || (chars[i] == '.' && !decimal && chars.get(i + 1).is_some_and(char::is_ascii_digit)))
            {
                decimal |= chars[i] == '.';
                i += 1;
            }
            let text: String = chars[start..i].iter().collect();
            let bad = || ParseError { position: start, message: format!("`{text}` isn't a number") };
            out.push(if decimal {
                (Tok::Dec(text.parse().map_err(|_| bad())?), start)
            } else {
                (Tok::Int(text.parse().map_err(|_| bad())?), start)
            });
        } else if c == '\'' || c == '"' {
            let start = i;
            i += 1;
            let mut text = String::new();
            loop {
                match chars.get(i) {
                    None => return Err(ParseError { position: start, message: "this string never ends".into() }),
                    Some('\\') => {
                        text.push(*chars.get(i + 1).unwrap_or(&'\\'));
                        i += 2;
                    }
                    Some(q) if *q == c => {
                        i += 1;
                        break;
                    }
                    Some(other) => {
                        text.push(*other);
                        i += 1;
                    }
                }
            }
            out.push((Tok::Str(text), start));
        } else {
            let rest: String = chars[i..chars.len().min(i + 2)].iter().collect();
            match OPERATORS.iter().find(|op| rest.starts_with(**op)) {
                Some(op) => {
                    out.push((Tok::Op(op), i));
                    i += op.len();
                }
                None => return Err(ParseError { position: i, message: format!("`{c}` can't be used here") }),
            }
        }
    }
    out.push((Tok::End, chars.len()));
    Ok(out)
}

struct Parser {
    toks: Vec<(Tok, usize)>,
    at: usize,
}

pub fn parse(src: &str) -> Result<Expr, ParseError> {
    let mut parser = Parser { toks: lex(src)?, at: 0 };
    let expr = parser.ternary()?;
    match parser.peek() {
        Tok::End => Ok(expr),
        _ => Err(parser.unexpected("the end of the expression")),
    }
}

impl Parser {
    fn peek(&self) -> &Tok {
        &self.toks[self.at].0
    }

    fn eat(&mut self, op: &str) -> bool {
        if matches!(self.peek(), Tok::Op(o) if *o == op) {
            self.at += 1;
            true
        } else {
            false
        }
    }

    fn expect(&mut self, op: &str) -> Result<(), ParseError> {
        if self.eat(op) { Ok(()) } else { Err(self.unexpected(&format!("`{op}`"))) }
    }

    fn unexpected(&self, wanted: &str) -> ParseError {
        let found = match self.peek() {
            Tok::Ident(s) => format!("`{s}`"),
            Tok::Int(n) => format!("`{n}`"),
            Tok::Dec(n) => format!("`{n}`"),
            Tok::Str(s) => format!("'{s}'"),
            Tok::Op(o) => format!("`{o}`"),
            Tok::End => "the end of the expression".to_string(),
        };
        ParseError { position: self.toks[self.at].1, message: format!("expected {wanted}, found {found}") }
    }

    fn ternary(&mut self) -> Result<Expr, ParseError> {
        let cond = self.binary(0)?;
        if self.eat("?") {
            let then = self.ternary()?;
            self.expect(":")?;
            let other = self.ternary()?;
            return Ok(Expr::Ternary(Box::new(cond), Box::new(then), Box::new(other)));
        }
        Ok(cond)
    }

    fn operator_at(&self, level: usize) -> Option<BinaryOp> {
        let op = match self.peek() {
            Tok::Op(o) => *o,
            Tok::Ident(s) if s == "in" => "in",
            _ => return None,
        };
        let found = match (level, op) {
            (0, "||") => BinaryOp::Or,
            (1, "&&") => BinaryOp::And,
            (2, "==") => BinaryOp::Eq,
            (2, "!=") => BinaryOp::Ne,
            (2, "<") => BinaryOp::Lt,
            (2, "<=") => BinaryOp::Le,
            (2, ">") => BinaryOp::Gt,
            (2, ">=") => BinaryOp::Ge,
            (2, "in") => BinaryOp::In,
            (3, "+") => BinaryOp::Add,
            (3, "-") => BinaryOp::Sub,
            (4, "*") => BinaryOp::Mul,
            (4, "/") => BinaryOp::Div,
            (4, "%") => BinaryOp::Rem,
            _ => return None,
        };
        Some(found)
    }

    fn binary(&mut self, level: usize) -> Result<Expr, ParseError> {
        if level == 5 {
            return self.unary();
        }
        let mut left = self.binary(level + 1)?;
        while let Some(op) = self.operator_at(level) {
            self.at += 1;
            let right = self.binary(level + 1)?;
            left = Expr::Binary(op, Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    fn unary(&mut self) -> Result<Expr, ParseError> {
        if self.eat("!") {
            return Ok(Expr::Unary(UnaryOp::Not, Box::new(self.unary()?)));
        }
        if self.eat("-") {
            return Ok(Expr::Unary(UnaryOp::Neg, Box::new(self.unary()?)));
        }
        self.postfix()
    }

    fn postfix(&mut self) -> Result<Expr, ParseError> {
        let mut expr = self.primary()?;
        while self.eat(".") {
            let Tok::Ident(name) = self.peek().clone() else {
                return Err(self.unexpected("a name after `.`"));
            };
            self.at += 1;
            expr = if self.eat("(") {
                Expr::Method(Box::new(expr), name, self.args()?)
            } else {
                Expr::Member(Box::new(expr), name)
            };
        }
        Ok(expr)
    }

    fn args(&mut self) -> Result<Vec<Expr>, ParseError> {
        let mut args = Vec::new();
        if self.eat(")") {
            return Ok(args);
        }
        loop {
            args.push(self.ternary()?);
            if self.eat(")") {
                return Ok(args);
            }
            self.expect(",")?;
        }
    }

    fn primary(&mut self) -> Result<Expr, ParseError> {
        let tok = self.peek().clone();
        match tok {
            Tok::Int(n) => {
                self.at += 1;
                Ok(Expr::Int(n))
            }
            Tok::Dec(n) => {
                self.at += 1;
                Ok(Expr::Dec(n))
            }
            Tok::Str(s) => {
                self.at += 1;
                Ok(Expr::Str(s))
            }
            Tok::Ident(name) => {
                self.at += 1;
                match name.as_str() {
                    "true" => Ok(Expr::Bool(true)),
                    "false" => Ok(Expr::Bool(false)),
                    "null" => Ok(Expr::Null),
                    _ if self.eat("(") => Ok(Expr::Call(name, self.args()?)),
                    _ => Ok(Expr::Ident(name)),
                }
            }
            Tok::Op("(") => {
                self.at += 1;
                let inner = self.ternary()?;
                self.expect(")")?;
                Ok(inner)
            }
            Tok::Op("[") => {
                self.at += 1;
                let mut items = Vec::new();
                if !self.eat("]") {
                    loop {
                        items.push(self.ternary()?);
                        if self.eat("]") {
                            break;
                        }
                        self.expect(",")?;
                    }
                }
                Ok(Expr::List(items))
            }
            _ => Err(self.unexpected("a value")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multiplication_binds_tighter_than_comparison() {
        let expr = parse("params.budget <= order.net_total * 0.05").unwrap();
        let Expr::Binary(BinaryOp::Le, _, right) = expr else { panic!("expected <=") };
        assert!(matches!(*right, Expr::Binary(BinaryOp::Mul, _, _)));
    }

    #[test]
    fn macros_stay_as_written() {
        let expr = parse("lines.exists(l, l.part.cover < days)").unwrap();
        assert!(matches!(expr, Expr::Method(_, name, args) if name == "exists" && args.len() == 2));
    }

    #[test]
    fn a_broken_expression_says_where() {
        let err = parse("a && (b").unwrap_err();
        assert_eq!(err.position, 7);
    }

    #[test]
    fn an_unended_string_is_an_error() {
        assert!(parse("status == 'delayed").is_err());
    }
}
