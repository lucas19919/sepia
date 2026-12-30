//! Translates CEL into Postgres SQL over the store's tables, including links, lists and money. The spec's
//! null rules were written to match SQL's, so logic and comparisons carry over directly.
//!
//! An expression can be translated four ways:
//! - `Guarded`: only records at or below a level exist, so a hidden record behaves as if it weren't there.
//! - `Only`: only the records in a set exist, as `Guarded` hides the rest. A signal's path is checked this way: it
//!   explains the signal if the rule still holds with nothing but the path's records.
//! - `Full`: every record exists. Only what an action checks and changes uses this, because the actor just
//!   learns whether it passed.
//! - `Reach`: finds out whether the expression follows a link into a hidden record, in which case its
//!   answer is withheld. It ignores `filter` conditions, so a withheld answer can reveal that a hidden
//!   record is linked, but nothing about what's in it.
//! - `Touched`: finds which records the value is read straight from, through `one` links, for the audit
//!   log. Lists aren't included, because a function can run over thousands of records to give one number.
//!
//! `with_values` gives an expression its `params` and `result`, which an action's expressions read.

use sepia_ontology::cel::{self, BinaryOp, Expr, UnaryOp};
use sepia_ontology::model::{Link, Ontology, Property};
use sepia_schema::{ident, table, text};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::rc::Rc;

/// The longest expression an actor may send, in bytes.
const LONGEST_EXPRESSION: usize = 4096;
/// The deepest an expression an actor sends may nest: brackets, and `!` or `-` in front of a value, each count one.
const DEEPEST_EXPRESSION: usize = 64;
/// The most operators and followed members (`a.b`) an expression an actor sends may hold. A chain such as
/// `a || b || c` nests one deeper for each, though it has no brackets.
const MOST_OPERATORS: usize = 128;

/// The longest pattern `matches` takes. Postgres runs it with `~`, and a long pattern can take a long time. One written
/// out is refused if it's longer, and one put together or read from a property, which is only known as it runs, matches
/// nothing if it is.
const LONGEST_PATTERN: usize = 200;

/// The most links joined to one table. Any past that are looked up where they're read, because Postgres takes longer
/// the more a question joins, however little the tables hold: up to seconds for a hundred links.
const MOST_JOINED: usize = 16;

/// Why an expression is too long or nests too deep to parse, if it is. The parser goes one call deeper for every
/// bracket and every `!` or `-` in front of a value, and checking and translating go one deeper for every operator in a
/// chain, and a request's thread has a small stack, so an expression a few hundred deep would end the whole process
/// rather than the request. So this is checked before parsing. Brackets, signs and operators inside quotes count too,
/// which only matters for a string holding dozens of them.
pub fn too_big(source: &str) -> Option<String> {
    if source.len() > LONGEST_EXPRESSION {
        return Some(format!("That expression is {} bytes long, and Sepia takes at most {LONGEST_EXPRESSION}.", source.len()));
    }
    let chars: Vec<char> = source.chars().collect();
    let (mut open, mut signs, mut deepest, mut operators) = (0usize, 0usize, 0usize, 0usize);
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        match c {
            '(' | '[' | '{' => {
                open += 1;
                signs = 0;
            }
            ')' | ']' | '}' => {
                open = open.saturating_sub(1);
                signs = 0;
            }
            // `!=`, `==`, `<=`, `>=`, `||` and `&&` are one operator each.
            '!' | '=' | '<' | '>' | '|' | '&' if next == Some('=') || (matches!(c, '|' | '&' | '=') && next == Some(c)) => {
                operators += 1;
                signs = 0;
                i += 1;
            }
            '!' => signs += 1,
            // A `-` may be a sign or a subtraction, so it counts as both.
            '-' => {
                signs += 1;
                operators += 1;
            }
            '<' | '>' | '+' | '*' | '/' | '%' | '?' => {
                operators += 1;
                signs = 0;
            }
            '.' if next.is_some_and(|n| n.is_alphabetic() || n == '_') => {
                operators += 1;
                signs = 0;
            }
            c if c.is_whitespace() => {}
            _ => signs = 0,
        }
        deepest = deepest.max(open + signs);
        i += 1;
    }
    operators += source.split(|c: char| !(c.is_alphanumeric() || c == '_')).filter(|word| *word == "in").count();
    if deepest > DEEPEST_EXPRESSION {
        return Some(format!("That expression nests {deepest} deep, and Sepia takes at most {DEEPEST_EXPRESSION} levels of brackets and signs."));
    }
    (operators > MOST_OPERATORS).then(|| format!("That expression holds {operators} operators and followed links, and Sepia takes at most {MOST_OPERATORS}."))
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    Text,
    Number,
    Bool,
    Date,
    Timestamp,
    Json,
}

/// What an expression works out to, as SQL.
#[derive(Debug, Clone)]
pub enum V {
    Null,
    Scalar { sql: String, kind: Kind },
    Money { amount: String, currency: String },
    Rec { ty: String, id: String, alias: Option<String> },
    List(Box<ListV>),
}

#[derive(Debug, Clone)]
pub struct ListV {
    pub from: String,
    pub wheres: Vec<String>,
    pub item: V,
}

impl ListV {
    fn where_sql(&self) -> String {
        if self.wheres.is_empty() { "TRUE".to_string() } else { self.wheres.join(" AND ") }
    }

    /// The list with joins added after what it's read from. Each gives at most one row per item, so the list
    /// keeps its items.
    fn joined(&self, joins: &str) -> ListV {
        let mut out = self.clone();
        out.from.push_str(joins);
        out
    }
}

/// The joins a lambda's body adds to its list, one for each `one` link it follows, and the links already joined,
/// so a link followed twice from the same record is joined once.
#[derive(Default)]
struct JoinScope {
    joins: Vec<String>,
    joined: HashMap<String, V>,
    /// Whether every item's value is wanted, as `map` wants them, so what's worked out once for an item can be joined
    /// too. A condition is better off working out only what it gets to.
    every_item: bool,
}

/// What one expression works out once and reads wherever it's mentioned: each is a row beside the ones before it. A
/// function's expression has its own, so a function mentioned three times in another is worked out once.
#[derive(Default)]
struct Once {
    /// The parts mentioned more than once, as they're written.
    repeated: HashSet<String>,
    worked_out: HashMap<String, V>,
    rows: Vec<String>,
}

impl Once {
    /// The rows, as what the value is read from.
    fn from_sql(&self) -> String {
        self.rows.join(" CROSS JOIN LATERAL ")
    }
}

/// Counts the parts of an expression that say the same, leaving out what's inside a lambda, which is about its items.
/// A part of something that's repeated isn't counted again.
fn repeated(e: &Expr, seen: &mut HashSet<String>, twice: &mut HashSet<String>) {
    if matches!(e, Expr::Null | Expr::Bool(_) | Expr::Int(_) | Expr::Dec(_) | Expr::Str(_)) {
        return;
    }
    let key = format!("{e:?}");
    if !seen.insert(key.clone()) {
        twice.insert(key);
        return;
    }
    match e {
        Expr::List(items) | Expr::Call(_, items) => items.iter().for_each(|x| repeated(x, seen, twice)),
        Expr::Member(base, _) => repeated(base, seen, twice),
        Expr::Method(base, name, args) => {
            repeated(base, seen, twice);
            if !matches!(name.as_str(), "map" | "filter" | "exists" | "all") {
                args.iter().for_each(|x| repeated(x, seen, twice));
            }
        }
        Expr::Unary(_, x) => repeated(x, seen, twice),
        Expr::Binary(_, a, b) => {
            repeated(a, seen, twice);
            repeated(b, seen, twice);
        }
        Expr::Ternary(a, b, c) => {
            repeated(a, seen, twice);
            repeated(b, seen, twice);
            repeated(c, seen, twice);
        }
        _ => {}
    }
}

/// Whether working this out reads the store, rather than a value that's at hand.
fn reads_the_store(sql: &str) -> bool {
    sql.contains("SELECT ")
}

/// The joins that expressions over the same record share, for a question that reads a whole set of them: a count, a
/// grouping, an order or a view. Each `one` link they follow from the record is then joined once for the whole set,
/// rather than looked up for each record. A question that stops at its first few records is better off looking them up.
pub struct Joins(Rc<RefCell<Vec<JoinScope>>>);

impl Default for Joins {
    fn default() -> Self {
        Self(Rc::new(RefCell::new(vec![JoinScope::default()])))
    }
}

impl Joins {
    /// What goes after the table the record is read from. Each gives at most one row for a record, so the set keeps its
    /// records.
    pub fn sql(&self) -> String {
        self.0.borrow()[0].joins.concat()
    }
}

/// The most functions worked out beside a page's records. The rest are worked out where they're read.
const MOST_SHARED: usize = 32;

/// What the columns of one page of records share: each function of the record that one of them always reads is worked out
/// once beside it, however many columns read it, and whichever functions they read it through.
#[derive(Default)]
pub struct Shared(Rc<RefCell<SharedRows>>);

#[derive(Default)]
struct SharedRows {
    worked_out: HashMap<String, V>,
    rows: Vec<String>,
}

impl Shared {
    /// What goes after the page's records, each a row for every one of them.
    pub fn sql(&self) -> String {
        self.0.borrow().rows.iter().map(|row| format!(" CROSS JOIN LATERAL {row}")).collect()
    }
}

/// The values under a name like `params`, already written as SQL.
pub type Values = HashMap<String, HashMap<String, V>>;

/// What a walk over an expression has found so far.
pub struct Walk<'a> {
    level: usize,
    hidden: Option<&'a BTreeSet<String>>,
    /// With this, a record only counts as above the level if it's also above its own type's usual level.
    usual: Option<HashMap<String, usize>>,
    found: RefCell<Vec<String>>,
    /// What's been walked, by lambda scope. Something walked outside a lambda covers its inside too, but
    /// not the other way round, because a lambda's body only runs if its list has items.
    seen: RefCell<Vec<HashMap<String, V>>>,
}

impl<'a> Walk<'a> {
    fn new(level: usize, hidden: Option<&'a BTreeSet<String>>) -> Self {
        Self { level, hidden, usual: None, found: RefCell::new(Vec::new()), seen: RefCell::new(vec![HashMap::new()]) }
    }

    /// The level above which a record of this type counts as hidden.
    fn limit(&self, ty: &str) -> usize {
        let usual = self.usual.as_ref().and_then(|levels| levels.get(ty)).copied().unwrap_or(0);
        self.level.max(usual)
    }

    fn holds_hidden(&self, ty: &str) -> bool {
        self.hidden.is_some_and(|hidden| hidden.contains(ty))
    }

    fn in_lambda(&self) -> bool {
        self.seen.borrow().len() > 1
    }

    fn seen(&self, key: &str) -> Option<V> {
        self.seen.borrow().iter().rev().find_map(|scope| scope.get(key).cloned())
    }

    fn remember(&self, key: String, value: V) {
        self.seen.borrow_mut().last_mut().expect("the outer scope stays").insert(key, value);
    }
}

#[derive(Clone, Copy)]
pub enum Mode<'a> {
    Guarded(usize),
    /// The records that exist, as SQL that gives each one's table and id: `VALUES ('objects."T"'::regclass::oid, 'id')`.
    /// See [`only_records`].
    Only(&'a str),
    Full,
    Reach(&'a Walk<'a>),
    Touched(&'a Walk<'a>),
}

pub struct Translator<'a> {
    ont: &'a Ontology,
    mode: Mode<'a>,
    records: Option<ListV>,
    root: Option<V>,
    locals: RefCell<Vec<(String, V)>>,
    values: Values,
    next: &'a Cell<usize>,
    depth: usize,
    /// One scope for each lambda being translated, innermost last, after the one [`Joins`] gives. With neither, a `one`
    /// link is looked up where it's read instead.
    scopes: Rc<RefCell<Vec<JoinScope>>>,
    once: RefCell<Once>,
    /// How many lambdas of this expression are being translated, each inside the one before.
    lambdas: Cell<usize>,
    /// Whether what's being translated is only worked out sometimes: a branch of a choice, or what `&&` and `||` get to.
    /// Nothing of it is worked out ahead, because that can be slow, or fail on what the condition is there to rule out.
    sometimes: Cell<bool>,
    shared: Option<Beside>,
}

/// What's worked out beside a page's record, for a translator to read, and to add to while its own expression is always
/// worked out for that record.
#[derive(Clone)]
struct Beside {
    record: String,
    rows: Rc<RefCell<SharedRows>>,
    adds: bool,
}

fn scalar(sql: String, kind: Kind) -> V {
    V::Scalar { sql, kind }
}

fn property_kind(p: &Property) -> Kind {
    match p.ty.as_str() {
        "integer" | "decimal" => Kind::Number,
        "boolean" => Kind::Bool,
        "date" => Kind::Date,
        "timestamp" => Kind::Timestamp,
        "list" => Kind::Json,
        _ => Kind::Text,
    }
}

/// The SQL [`Mode::Only`] takes for a set of records, each as its type and id. An empty set gives a set nothing is in.
pub fn only_records<'r>(records: impl IntoIterator<Item = (&'r str, &'r str)>) -> String {
    let rows: Vec<String> = records.into_iter().map(|(ty, id)| format!("({}::regclass::oid, {})", text(&table(ty)), text(id))).collect();
    if rows.is_empty() { "SELECT NULL::oid, NULL::text WHERE FALSE".to_string() } else { format!("VALUES {}", rows.join(", ")) }
}

/// A condition that's true if `source` follows a link into a record above `level`, or nothing if it
/// can't, because no record of any type it reaches is hidden.
pub fn reach_sql(ont: &Ontology, level: usize, hidden: &BTreeSet<String>, root: V, source: &str, next: &Cell<usize>) -> Result<Option<String>, String> {
    if hidden.is_empty() {
        return Ok(None);
    }
    let walk = Walk::new(level, Some(hidden));
    Translator::new(ont, Mode::Reach(&walk), Some(root), next).translate(source)?;
    let found = walk.found.take();
    Ok(if found.is_empty() { None } else { Some(format!("({})", found.join(" OR "))) })
}

/// A condition that's true if `source` follows a link into a record raised above where its value is going,
/// which is the higher of `ceiling` and that record's usual level, or nothing if it follows no link.
pub fn raised_sql(ont: &Ontology, ceiling: usize, values: &Values, root: V, source: &str, next: &Cell<usize>) -> Result<Option<String>, String> {
    let all: BTreeSet<String> = ont.object_types.keys().cloned().collect();
    let mut walk = Walk::new(ceiling, Some(&all));
    walk.usual = Some(ont.object_types.iter().map(|(ty, t)| (ty.clone(), ont.levels.iter().position(|l| *l == t.security.read.level).unwrap_or(0))).collect());
    Translator::new(ont, Mode::Reach(&walk), Some(root), next).with_values(values.clone()).translate(source)?;
    let found = walk.found.take();
    Ok(if found.is_empty() { None } else { Some(format!("({})", found.join(" OR "))) })
}

/// A list of the records `source` reads its value straight from, or nothing if it stays on its record.
/// Hidden ones come out empty and are dropped.
pub fn touched_sql(ont: &Ontology, level: usize, root: V, source: &str, next: &Cell<usize>) -> Result<Option<String>, String> {
    let walk = Walk::new(level, None);
    Translator::new(ont, Mode::Touched(&walk), Some(root), next).translate(source)?;
    let found = walk.found.take();
    Ok(if found.is_empty() { None } else { Some(format!("array_remove(ARRAY[{}]::text[], NULL)", found.join(", "))) })
}

impl<'a> Translator<'a> {
    pub fn new(ont: &'a Ontology, mode: Mode<'a>, root: Option<V>, next: &'a Cell<usize>) -> Self {
        Self { ont, mode, records: None, root, locals: RefCell::new(Vec::new()), values: Values::new(), next, depth: 0, scopes: Rc::default(), once: RefCell::default(), lambdas: Cell::new(0), sometimes: Cell::new(false), shared: None }
    }

    pub fn with_values(mut self, values: Values) -> Self {
        self.values = values;
        self
    }

    /// Joins the `one` links it follows from its record, and leaves the joins in `joins`.
    pub fn joining(mut self, joins: &Joins) -> Self {
        self.scopes = Rc::clone(&joins.0);
        self
    }

    /// Works the record's functions out in `shared`, for all the page's columns to read.
    pub fn sharing(mut self, shared: &Shared) -> Self {
        if let Some(V::Rec { id, .. }) = &self.root {
            self.shared = Some(Beside { record: id.clone(), rows: Rc::clone(&shared.0), adds: true });
        }
        self
    }

    /// Translates something that's only worked out sometimes.
    fn sometimes<R>(&self, f: impl FnOnce() -> R) -> R {
        let was = self.sometimes.replace(true);
        let result = f();
        self.sometimes.set(was);
        result
    }

    pub fn over_records(mut self, records: ListV) -> Self {
        self.records = Some(records);
        self
    }

    pub fn translate(&self, source: &str) -> Result<V, String> {
        let (value, rows) = self.worked_out(source)?;
        Ok(match value {
            value if rows.is_empty() => value,
            V::Money { amount, currency } => V::Money { amount: format!("(SELECT {amount} FROM {rows})"), currency: format!("(SELECT {currency} FROM {rows})") },
            V::Scalar { sql, kind } => scalar(format!("(SELECT {sql} FROM {rows})"), kind),
            other => other,
        })
    }

    /// What an expression works out to, and the rows it reads what it mentions more than once from. Only a value has
    /// them: a list or a record is written out whole.
    fn worked_out(&self, source: &str) -> Result<(V, String), String> {
        let expr = cel::parse(source).map_err(|e| format!("{}, at character {}", e.message, e.position + 1))?;
        if self.walk().is_none() {
            let mut twice = HashSet::new();
            repeated(&expr, &mut HashSet::new(), &mut twice);
            *self.once.borrow_mut() = Once { repeated: twice, ..Once::default() };
        }
        let value = self.expr(&expr)?;
        let once = self.once.take();
        if once.rows.is_empty() || matches!(value, V::Null) {
            return Ok((value, String::new()));
        }
        if matches!(value, V::Money { .. } | V::Scalar { .. }) {
            return Ok((value, once.from_sql()));
        }
        self.lambdas.set(1);
        let value = self.expr(&expr);
        self.lambdas.set(0);
        Ok((value?, String::new()))
    }

    /// Keeps a value that's read from `row`, a SELECT that gives it as `value`, and money's currency beside it. Outside
    /// a lambda it's a row of the expression's own, and in one whose every item is wanted it's joined to each item.
    /// Anywhere else there's nowhere to keep it, so it gives nothing.
    fn keep(&self, row: &str) -> Option<String> {
        if self.walk().is_some() || self.sometimes.get() {
            return None;
        }
        if self.lambdas.get() == 0 {
            let alias = self.alias("o");
            self.once.borrow_mut().rows.push(format!("({row}) {alias}"));
            return Some(alias);
        }
        let mut scopes = self.scopes.borrow_mut();
        let scope = scopes.last_mut().filter(|s| s.every_item && s.joins.len() < MOST_JOINED)?;
        let alias = self.alias("o");
        scope.joins.push(format!(" CROSS JOIN LATERAL ({row}) {alias}"));
        Some(alias)
    }

    /// A value mentioned more than once, kept so it's worked out once. One that's at hand is as quick to read again.
    /// `OFFSET 0` stops Postgres from writing it out at each mention.
    fn kept(&self, value: V) -> V {
        match &value {
            V::Scalar { sql, kind } if reads_the_store(sql) => self.keep(&format!("SELECT {sql} AS value OFFSET 0")).map(|o| scalar(format!("{o}.value"), *kind)),
            V::Money { amount, currency } if reads_the_store(amount) || reads_the_store(currency) => self.kept_money(&format!("SELECT {amount} AS value, {currency} AS currency OFFSET 0")),
            _ => None,
        }
        .unwrap_or(value)
    }

    /// Keeps what a function of the page's record works out to, read from `from`, for every column to read. One that's at
    /// hand, or that gives records, is written out where it's read.
    fn share(&self, shared: &mut SharedRows, name: &str, value: &V, from: &str) -> Option<V> {
        let columns = match value {
            V::Scalar { sql, .. } => format!("{sql} AS value"),
            V::Money { amount, currency } => format!("{amount} AS value, {currency} AS currency"),
            _ => return None,
        };
        if (from.is_empty() && !reads_the_store(&columns)) || shared.rows.len() >= MOST_SHARED {
            return None;
        }
        let alias = self.alias("f");
        shared.rows.push(format!("(SELECT {columns}{from} OFFSET 0) {alias}"));
        let kept = match value {
            V::Scalar { kind, .. } => scalar(format!("{alias}.value"), *kind),
            _ => V::Money { amount: format!("{alias}.value"), currency: format!("{alias}.currency") },
        };
        shared.worked_out.insert(name.to_string(), kept.clone());
        Some(kept)
    }

    fn kept_money(&self, row: &str) -> Option<V> {
        self.keep(row).map(|o| V::Money { amount: format!("{o}.value"), currency: format!("{o}.currency") })
    }

    fn alias(&self, prefix: &str) -> String {
        let n = self.next.get() + 1;
        self.next.set(n);
        format!("{prefix}{n}")
    }

    fn guard(&self, alias: &str) -> String {
        match self.mode {
            Mode::Guarded(level) => format!("{alias}._level <= {level}"),
            Mode::Only(records) => format!("({alias}.tableoid, {alias}._id) IN ({records})"),
            Mode::Touched(walk) => format!("{alias}._level <= {}", walk.level),
            Mode::Full | Mode::Reach(_) => "TRUE".to_string(),
        }
    }

    fn walk(&self) -> Option<&'a Walk<'a>> {
        match self.mode {
            Mode::Reach(walk) | Mode::Touched(walk) => Some(walk),
            Mode::Guarded(_) | Mode::Only(_) | Mode::Full => None,
        }
    }

    /// The columns an item becomes inside a subquery. `like` sets the shape when the item is null.
    fn columns(item: &V, like: &V) -> Result<String, String> {
        match (item, like) {
            (V::Money { amount, currency }, _) => Ok(format!("{amount} AS value, {currency} AS currency")),
            (V::Null, V::Money { .. }) => Ok("NULL AS value, NULL AS currency".to_string()),
            (V::Null, _) => Ok("NULL AS value".to_string()),
            (V::List(_), _) => Err("a list can't go inside a list".to_string()),
            (item, _) => Ok(format!("{} AS value", single_column(item)?)),
        }
    }

    /// The item again, outside a subquery called `alias`, and the join it needs. The join is guarded,
    /// because a record written out by hand hasn't passed the guard yet.
    fn outside(&self, item: &V, alias: &str) -> (V, String) {
        match item {
            V::Money { .. } => (V::Money { amount: format!("{alias}.value"), currency: format!("{alias}.currency") }, String::new()),
            V::Rec { ty, .. } if ty == "Document" => (V::Rec { ty: ty.clone(), id: format!("{alias}.value"), alias: None }, String::new()),
            V::Rec { ty, .. } => {
                let node = self.alias("a");
                let join = format!(" JOIN {} {node} ON {node}._id = {alias}.value AND {}", table(ty), self.guard(&node));
                (V::Rec { ty: ty.clone(), id: format!("{node}._id"), alias: Some(node) }, join)
            }
            V::Scalar { kind, .. } => (scalar(format!("{alias}.value"), *kind), String::new()),
            V::Null | V::List(_) => (V::Null, String::new()),
        }
    }

    /// Each item of `list` becomes every item of `inner`, which can refer to it.
    fn flatten(&self, list: &ListV, inner: &ListV) -> Result<ListV, String> {
        let n = self.alias("n");
        let (item, join) = self.outside(&inner.item, &n);
        Ok(ListV {
            from: format!(
                "{} CROSS JOIN LATERAL (SELECT {} FROM {} WHERE {}) {n}{join}",
                list.from,
                Self::columns(&inner.item, &inner.item)?,
                inner.from,
                inner.where_sql(),
            ),
            wheres: list.wheres.clone(),
            item,
        })
    }

    /// A list with no items. It has no shape to give, so anything using it takes its shape from elsewhere.
    fn empty_list(&self, item: V) -> ListV {
        let alias = self.alias("e");
        let from = format!("(SELECT NULL::text AS value WHERE FALSE) {alias}");
        let item = match item {
            V::Rec { ty, .. } => V::Rec { ty, id: format!("{alias}.value"), alias: None },
            other => other,
        };
        ListV { from, wheres: Vec::new(), item }
    }

    fn expr(&self, e: &Expr) -> Result<V, String> {
        if self.lambdas.get() > 0 || self.once.borrow().repeated.is_empty() {
            return self.write_out(e);
        }
        let key = format!("{e:?}");
        if !self.once.borrow().repeated.contains(&key) {
            return self.write_out(e);
        }
        if let Some(value) = self.once.borrow().worked_out.get(&key) {
            return Ok(value.clone());
        }
        if self.sometimes.get() {
            return self.write_out(e);
        }
        let value = self.kept(self.write_out(e)?);
        self.once.borrow_mut().worked_out.insert(key, value.clone());
        Ok(value)
    }

    fn write_out(&self, e: &Expr) -> Result<V, String> {
        match e {
            Expr::Null => Ok(V::Null),
            Expr::Bool(b) => Ok(scalar(if *b { "TRUE" } else { "FALSE" }.to_string(), Kind::Bool)),
            Expr::Int(n) => Ok(scalar(n.to_string(), Kind::Number)),
            // A decimal too large for an f64 parses as infinity, which would reach SQL as the bare word `inf`.
            Expr::Dec(n) if !n.is_finite() => Err("a number that large can't be used: write one that fits in 15 or so digits".to_string()),
            Expr::Dec(n) => Ok(scalar(format!("{n:?}"), Kind::Number)),
            Expr::Str(s) => Ok(scalar(text(s), Kind::Text)),
            Expr::List(items) => self.literal_list(items),
            Expr::Ident(name) => self.identifier(name),
            Expr::Member(base, name) => {
                if let Expr::Ident(space) = &**base
                    && let Some(values) = self.values.get(space)
                {
                    let value = values.get(name).cloned().unwrap_or(V::Null);
                    // A record given as a parameter is read the same as one reached by a link.
                    if let (Mode::Reach(walk), V::Rec { ty, id, .. }) = (self.mode, &value)
                        && walk.holds_hidden(ty)
                    {
                        let node = self.alias("a");
                        walk.found.borrow_mut().push(format!("EXISTS (SELECT 1 FROM {} {node} WHERE {node}._id = {id} AND {node}._level > {})", table(ty), walk.limit(ty)));
                    }
                    return Ok(value);
                }
                let value = self.expr(base)?;
                self.follow(&value, name)
            }
            Expr::Method(recv, name, args) => self.method(recv, name, args),
            Expr::Call(name, args) => self.call(name, args),
            Expr::Unary(UnaryOp::Not, x) => Ok(scalar(format!("(NOT {})", self.boolean(x)?), Kind::Bool)),
            Expr::Unary(UnaryOp::Neg, x) => match self.expr(x)? {
                // The space matters: two minus signs together start a comment in SQL.
                V::Money { amount, currency } => Ok(V::Money { amount: format!("(- {amount})"), currency }),
                V::Scalar { sql, kind } => Ok(scalar(format!("(- {sql})"), kind)),
                V::Null => Ok(V::Null),
                _ => Err("`-` needs a number".to_string()),
            },
            Expr::Ternary(c, a, b) => {
                let cond = self.boolean(c)?;
                let (ta, tb) = self.sometimes(|| Ok::<_, String>((self.expr(a)?, self.expr(b)?)))?;
                self.choose(&cond, ta, tb)
            }
            Expr::Binary(op, l, r) => self.binary(*op, l, r),
        }
    }

    fn literal_list(&self, items: &[Expr]) -> Result<V, String> {
        let values = items.iter().map(|x| self.expr(x)).collect::<Result<Vec<_>, _>>()?;
        let like = values.iter().find(|v| !matches!(v, V::Null)).cloned().unwrap_or(V::Null);
        if values.is_empty() {
            return Ok(V::List(Box::new(self.empty_list(V::Null))));
        }
        let mut rows = Vec::new();
        for value in &values {
            rows.push(match (value, &like) {
                (V::Money { amount, currency }, _) => format!("({amount}, {currency})"),
                (V::Null, V::Money { .. }) => "(NULL, NULL)".to_string(),
                (value, _) => format!("({})", single_column(value)?),
            });
        }
        let alias = self.alias("v");
        let columns = if matches!(like, V::Money { .. }) { "value, currency" } else { "value" };
        let (item, join) = self.outside(&like, &alias);
        Ok(V::List(Box::new(ListV { from: format!("(VALUES {}) AS {alias}({columns}){join}", rows.join(", ")), wheres: Vec::new(), item })))
    }

    fn choose(&self, cond: &str, a: V, b: V) -> Result<V, String> {
        match (a, b) {
            (V::Money { amount: x, currency: cx }, V::Money { amount: y, currency: cy }) => Ok(V::Money {
                amount: format!("(CASE WHEN {cond} THEN {x} ELSE {y} END)"),
                currency: format!("(CASE WHEN {cond} THEN {cx} ELSE {cy} END)"),
            }),
            (V::Money { amount, currency }, V::Null) => Ok(V::Money {
                amount: format!("(CASE WHEN {cond} THEN {amount} END)"),
                currency: format!("(CASE WHEN {cond} THEN {currency} END)"),
            }),
            (V::Null, V::Money { amount, currency }) => Ok(V::Money {
                amount: format!("(CASE WHEN {cond} THEN NULL ELSE {amount} END)"),
                currency: format!("(CASE WHEN {cond} THEN NULL ELSE {currency} END)"),
            }),
            (V::Scalar { sql: x, kind }, V::Scalar { sql: y, .. }) => Ok(scalar(format!("(CASE WHEN {cond} THEN {x} ELSE {y} END)"), kind)),
            (V::Scalar { sql, kind }, V::Null) => Ok(scalar(format!("(CASE WHEN {cond} THEN {sql} END)"), kind)),
            (V::Null, V::Scalar { sql, kind }) => Ok(scalar(format!("(CASE WHEN {cond} THEN NULL ELSE {sql} END)"), kind)),
            (V::Null, V::Null) => Ok(V::Null),
            (V::Rec { ty, id: x, .. }, V::Rec { id: y, .. }) => Ok(V::Rec { ty, id: format!("(CASE WHEN {cond} THEN {x} ELSE {y} END)"), alias: None }),
            (V::Rec { ty, id, .. }, V::Null) => Ok(V::Rec { ty, id: format!("(CASE WHEN {cond} THEN {id} END)"), alias: None }),
            (V::Null, V::Rec { ty, id, .. }) => Ok(V::Rec { ty, id: format!("(CASE WHEN {cond} THEN NULL ELSE {id} END)"), alias: None }),
            (V::List(mut list), V::Null) => {
                list.wheres.push(format!("COALESCE({cond}, FALSE)"));
                Ok(V::List(list))
            }
            (V::Null, V::List(mut list)) => {
                list.wheres.push(format!("NOT COALESCE({cond}, FALSE)"));
                Ok(V::List(list))
            }
            (V::List(a), V::List(b)) => {
                let like = if matches!(a.item, V::Null) { b.item.clone() } else { a.item.clone() };
                let t = self.alias("t");
                let (item, join) = self.outside(&like, &t);
                Ok(V::List(Box::new(ListV {
                    from: format!(
                        "(SELECT {} FROM {} WHERE {} AND COALESCE({cond}, FALSE) UNION ALL SELECT {} FROM {} WHERE {} AND NOT COALESCE({cond}, FALSE)) {t}{join}",
                        Self::columns(&a.item, &like)?,
                        a.from,
                        a.where_sql(),
                        Self::columns(&b.item, &like)?,
                        b.from,
                        b.where_sql(),
                    ),
                    wheres: Vec::new(),
                    item,
                })))
            }
            _ => Err("the two branches of a ternary don't match".to_string()),
        }
    }

    fn identifier(&self, name: &str) -> Result<V, String> {
        if let Some((_, value)) = self.locals.borrow().iter().rev().find(|(n, _)| n == name) {
            return Ok(value.clone());
        }
        match name {
            "this" => self.root.clone().ok_or_else(|| "`this` means nothing here".to_string()),
            "records" => self.records.clone().map(|l| V::List(Box::new(l))).ok_or_else(|| "`records` needs a metric".to_string()),
            _ => {
                let root = self.root.clone().ok_or_else(|| format!("`{name}` needs a record"))?;
                self.follow(&root, name)
            }
        }
    }

    /// A link by either of its names: the link as seen from `ty`, the name it's declared under, and whether
    /// `ty` is the side that declares it.
    pub fn link_of(&self, ty: &str, name: &str) -> Option<(Link, String, bool)> {
        if let Some(l) = self.ont.object_types.get(ty).and_then(|t| t.links.get(name)) {
            return Some((l.clone(), name.to_string(), true));
        }
        for (owner, t) in &self.ont.object_types {
            for (declared, l) in &t.links {
                if l.to == ty && l.inverse == name {
                    let mut inverse = l.clone();
                    inverse.to = owner.clone();
                    inverse.cardinality = l.inverse_cardinality.clone();
                    return Some((inverse, declared.clone(), false));
                }
            }
        }
        None
    }

    /// The condition that finds a link's rows, the column holding the far record's id, and the alias.
    fn link_sql(&self, ty: &str, declared: &str, forward: bool, l: &Link, source_id: &str) -> (String, String, String) {
        let links = self.alias("l");
        let matching = if forward {
            format!("{links}.from_type = {} AND {links}.link = {} AND {links}.from_id = {source_id}", text(ty), text(declared))
        } else {
            // Naming to_type lets Postgres use the index on (to_type, to_id).
            format!("{links}.from_type = {} AND {links}.link = {} AND {links}.to_type = {} AND {links}.to_id = {source_id}", text(&l.to), text(declared), text(ty))
        };
        let far = format!("{links}.{}", if forward { "to_id" } else { "from_id" });
        (matching, far, links)
    }

    /// The ids at the far end of a link from one record, for looking them up, and the type they're of.
    pub fn link_ids(&self, ty: &str, name: &str, source_id: &str) -> Result<(String, String), String> {
        let (link, declared, forward) = self.link_of(ty, name).ok_or_else(|| format!("{ty} has no link `{name}`"))?;
        let (matching, far, links) = self.link_sql(ty, &declared, forward, &link, source_id);
        Ok((link.to, format!("SELECT {far} FROM sepia.links {links} WHERE {matching}")))
    }

    /// The ids at the far end of a link from every record in a set, given as a query that returns their `_id`s,
    /// and the type they're of. The caller makes that query safe to run first.
    pub fn set_link_ids(&self, ty: &str, name: &str, source_ids: &str) -> Result<(String, String), String> {
        let (link, declared, forward) = self.link_of(ty, name).ok_or_else(|| format!("{ty} has no link `{name}`"))?;
        let set = self.alias("set");
        let (matching, far, links) = self.link_sql(ty, &declared, forward, &link, &format!("{set}._id"));
        Ok((link.to, format!("SELECT {far} FROM sepia.links {links} JOIN ({source_ids}) {set} ON TRUE WHERE {matching}")))
    }

    fn follow(&self, value: &V, name: &str) -> Result<V, String> {
        match value {
            V::Rec { ty, id, alias } => self.member(ty, id, alias.as_deref(), name),
            V::List(list) => self.follow_list(list, name),
            V::Null => Ok(V::Null),
            _ => Err(format!("can't read `{name}` from this")),
        }
    }

    fn member(&self, ty: &str, id: &str, alias: Option<&str>, name: &str) -> Result<V, String> {
        // The store holds no documents yet, so there's nothing to read from one.
        if ty == "Document" {
            return Ok(V::Null);
        }
        if name == "source_missing" {
            return Ok(self.column(ty, id, alias, "_source_missing", Kind::Bool));
        }
        let t = self.ont.object_types.get(ty).ok_or_else(|| format!("{ty} isn't stored yet"))?;
        if let Some(p) = t.properties.get(name) {
            if p.ty == "money" {
                let amount = self.column(ty, id, alias, &format!("{name}__amount"), Kind::Number);
                let currency = self.column(ty, id, alias, &format!("{name}__currency"), Kind::Text);
                return match (amount, currency) {
                    (V::Scalar { sql: amount, .. }, V::Scalar { sql: currency, .. }) => Ok(V::Money { amount, currency }),
                    _ => unreachable!("column gives a scalar"),
                };
            }
            return Ok(self.column(ty, id, alias, name, property_kind(p)));
        }
        if let Some(f) = t.functions.get(name) {
            if f.over == "set" {
                return Err(format!("`{name}` is a metric, so an expression can't use it"));
            }
            if self.depth > 24 {
                return Err("functions nest too deeply".to_string());
            }
            let key = format!("function:{ty}.{name}@{id}");
            if let Some(walk) = self.walk()
                && let Some(value) = walk.seen(&key)
            {
                return Ok(value);
            }
            let shared = self.shared.as_ref().filter(|s| s.record == id).map(|s| Beside { adds: s.adds && self.lambdas.get() == 0 && !self.sometimes.get(), ..s.clone() });
            if let Some(value) = shared.as_ref().and_then(|s| s.rows.borrow().worked_out.get(name).cloned()) {
                return Ok(value);
            }
            let inner = Translator {
                ont: self.ont,
                mode: self.mode,
                records: None,
                root: Some(V::Rec { ty: ty.to_string(), id: id.to_string(), alias: alias.map(str::to_string) }),
                locals: RefCell::new(Vec::new()),
                values: Values::new(),
                next: self.next,
                depth: self.depth + 1,
                scopes: Rc::clone(&self.scopes),
                once: RefCell::default(),
                lambdas: Cell::new(0),
                sometimes: Cell::new(false),
                shared: shared.clone(),
            };
            let (value, rows) = inner.worked_out(&f.expression)?;
            let from = if rows.is_empty() { String::new() } else { format!(" FROM {rows}") };
            if let Some(shared) = shared.filter(|s| s.adds)
                && let Some(value) = self.share(&mut shared.rows.borrow_mut(), name, &value, &from)
            {
                return Ok(value);
            }
            let value = match value {
                // Money is two columns, so it's kept here for both to be read from the one row.
                V::Money { amount, currency } if !rows.is_empty() || reads_the_store(&amount) => {
                    let (last, row) = (if rows.is_empty() { " OFFSET 0" } else { "" }, format!("SELECT {amount} AS value, {currency} AS currency{from}"));
                    self.kept_money(&format!("{row}{last}")).unwrap_or_else(|| {
                        let one = |column: String| if rows.is_empty() { column } else { format!("(SELECT {column}{from})") };
                        V::Money { amount: one(amount), currency: one(currency) }
                    })
                }
                V::Scalar { sql, kind } if !rows.is_empty() => scalar(format!("(SELECT {sql}{from})"), kind),
                other => other,
            };
            if let Some(walk) = self.walk() {
                walk.remember(key, value.clone());
            }
            return Ok(value);
        }
        let (link, declared, forward) = self.link_of(ty, name).ok_or_else(|| format!("{ty} has no member `{name}`"))?;
        if link.to == "Document" {
            return Ok(if link.cardinality == "one" {
                V::Null
            } else {
                V::List(Box::new(self.empty_list(V::Rec { ty: link.to, id: String::new(), alias: None })))
            });
        }
        // Walking the same one link again reuses its SQL, so what follows it is recognised as the same too.
        let key = format!("one:{ty}.{name}@{id}");
        if let Some(walk) = self.walk()
            && let Some(value) = walk.seen(&key)
        {
            return Ok(value);
        }
        let target = table(&link.to);
        let (matching, far, links) = self.link_sql(ty, &declared, forward, &link, id);
        let node = self.alias("a");
        if let Mode::Reach(walk) = self.mode
            && walk.holds_hidden(&link.to)
        {
            let key = format!("link:{ty}.{name}@{id}");
            if walk.seen(&key).is_none() {
                walk.remember(key, V::Null);
                walk.found.borrow_mut().push(format!(
                    "EXISTS (SELECT 1 FROM sepia.links {links} JOIN {target} {node} ON {node}._id = {far} WHERE {matching} AND {node}._level > {})",
                    walk.limit(&link.to)
                ));
            }
        }
        if link.cardinality == "one" {
            if let Some(value) = self.join_one(ty, &declared, forward, &link, id) {
                return Ok(value);
            }
            // A link a source filled with more than one record reads as the first of them the actor may read,
            // the same as the join gives.
            let value = V::Rec {
                ty: link.to.clone(),
                id: format!(
                    "(SELECT {far} FROM sepia.links {links} JOIN {target} {node} ON {node}._id = {far} WHERE {matching} AND {guard} ORDER BY {far} LIMIT 1)",
                    guard = self.guard(&node),
                ),
                alias: None,
            };
            if let Some(walk) = self.walk() {
                walk.remember(key, value.clone());
                if let (Mode::Touched(_), false, V::Rec { id, .. }) = (self.mode, walk.in_lambda(), &value) {
                    walk.found.borrow_mut().push(format!("{} || '/' || {id}", text(&link.to)));
                }
            }
            return Ok(value);
        }
        Ok(V::List(Box::new(ListV {
            from: format!("sepia.links {links} JOIN {target} {node} ON {node}._id = {far}"),
            wheres: vec![matching, self.guard(&node)],
            item: V::Rec { ty: link.to.clone(), id: format!("{node}._id"), alias: Some(node) },
        })))
    }

    /// Inside a lambda, a `one` link becomes a join on the lambda's list, and with [`Joins`] one on the record's own
    /// table, so Postgres can join every item's linked record at once, rather than look each one up. The join gives at
    /// most one row per item: of the records the link holds that the actor may read, the one with the lowest id, which
    /// is what looking it up gives. Every record it reaches passes the guard, and so does every record it passes over,
    /// so a hidden record never decides which one is shown. With nothing to join to, with `MOST_JOINED` joined already,
    /// or when looking for hidden records, it gives nothing.
    fn join_one(&self, ty: &str, declared: &str, forward: bool, link: &Link, source_id: &str) -> Option<V> {
        if !matches!(self.mode, Mode::Guarded(_) | Mode::Only(_) | Mode::Full) || self.scopes.borrow().is_empty() {
            return None;
        }
        let key = format!("{ty}.{declared}.{forward}@{source_id}");
        if let Some(value) = self.scopes.borrow().iter().rev().find_map(|scope| scope.joined.get(&key).cloned()) {
            return Some(value);
        }
        if self.scopes.borrow().last().is_some_and(|scope| scope.joins.len() >= MOST_JOINED) {
            return None;
        }
        let (near, far) = if forward { ("from_id", "to_id") } else { ("to_id", "from_id") };
        let rows = |l: &str| {
            if forward {
                format!("{l}.from_type = {} AND {l}.link = {}", text(ty), text(declared))
            } else {
                format!("{l}.from_type = {} AND {l}.link = {} AND {l}.to_type = {}", text(&link.to), text(declared), text(ty))
            }
        };
        let target = table(&link.to);
        let (links, node, earlier, earlier_node, joined) = (self.alias("l"), self.alias("a"), self.alias("l"), self.alias("a"), self.alias("j"));
        let join = format!(
            " LEFT JOIN (SELECT {links}.{near} AS _from, {node}.* FROM sepia.links {links} JOIN {target} {node} ON {node}._id = {links}.{far} AND {guard}
                WHERE {matching} AND NOT EXISTS (SELECT 1 FROM sepia.links {earlier} JOIN {target} {earlier_node} ON {earlier_node}._id = {earlier}.{far} AND {earlier_guard}
                  WHERE {earlier_matching} AND {earlier}.{near} = {links}.{near} AND {earlier}.{far} < {links}.{far})) {joined} ON {joined}._from = {source_id}",
            guard = self.guard(&node),
            matching = rows(&links),
            earlier_guard = self.guard(&earlier_node),
            earlier_matching = rows(&earlier),
        );
        let value = V::Rec { ty: link.to.clone(), id: format!("{joined}._id"), alias: Some(joined) };
        let mut scopes = self.scopes.borrow_mut();
        let scope = scopes.last_mut().expect("checked above");
        scope.joins.push(join);
        scope.joined.insert(key, value.clone());
        Some(value)
    }

    fn column(&self, ty: &str, id: &str, alias: Option<&str>, column: &str, kind: Kind) -> V {
        match alias {
            Some(a) => scalar(format!("{a}.{}", ident(column)), kind),
            None => {
                let x = self.alias("x");
                scalar(
                    format!(
                        "(SELECT {x}.{c} FROM {t} {x} WHERE {x}._id = {id} AND {guard})",
                        c = ident(column),
                        t = table(ty),
                        guard = self.guard(&x),
                    ),
                    kind,
                )
            }
        }
    }

    fn follow_list(&self, list: &ListV, name: &str) -> Result<V, String> {
        let V::Rec { ty, id, alias } = &list.item else {
            return Err(format!("can't read `{name}` from a list of values"));
        };
        // Within a list, a link becomes a join, which flattens the list as the spec says.
        if let Some((link, declared, forward)) = self.link_of(ty, name) {
            if link.to == "Document" {
                return Ok(V::List(Box::new(self.empty_list(V::Rec { ty: link.to, id: String::new(), alias: None }))));
            }
            let (matching, far, links) = self.link_sql(ty, &declared, forward, &link, id);
            let node = self.alias("a");
            let target = table(&link.to);
            if let Mode::Reach(walk) = self.mode
                && walk.holds_hidden(&link.to)
            {
                walk.found.borrow_mut().push(format!(
                    "EXISTS (SELECT 1 FROM {from} JOIN sepia.links {links} ON {matching} JOIN {target} {node} ON {node}._id = {far} WHERE {wheres} AND {node}._level > {level})",
                    from = list.from,
                    wheres = list.where_sql(),
                    level = walk.limit(&link.to),
                ));
            }
            let mut out = list.clone();
            out.from = format!(
                "{} JOIN sepia.links {links} ON {matching} JOIN {target} {node} ON {node}._id = {far} AND {guard}",
                list.from,
                guard = self.guard(&node),
            );
            out.item = V::Rec { ty: link.to.clone(), id: format!("{node}._id"), alias: Some(node) };
            return Ok(V::List(Box::new(out)));
        }
        let (value, joins) = self.in_lambda(list, true, || self.member(ty, id, alias.as_deref(), name));
        let list = &list.joined(&joins);
        match value? {
            V::List(inner) => Ok(V::List(Box::new(self.flatten(list, &inner)?))),
            other => {
                let mut out = list.clone();
                out.item = other;
                Ok(V::List(Box::new(out)))
            }
        }
    }

    fn with_local<R>(&self, name: &str, value: V, f: impl FnOnce() -> R) -> R {
        self.locals.borrow_mut().push((name.to_string(), value));
        let result = f();
        self.locals.borrow_mut().pop();
        result
    }

    /// Runs `f` as a lambda over `list`, and gives the joins it added, which go after the list's `from`. When
    /// looking for hidden records, anything it finds refers to the list's items, so it's checked across all of them.
    fn in_lambda<R>(&self, list: &ListV, every_item: bool, f: impl FnOnce() -> R) -> (R, String) {
        let Some(walk) = self.walk() else {
            self.scopes.borrow_mut().push(JoinScope { every_item, ..JoinScope::default() });
            self.lambdas.set(self.lambdas.get() + 1);
            let sometimes = self.sometimes.replace(false);
            let result = f();
            self.sometimes.set(sometimes);
            self.lambdas.set(self.lambdas.get() - 1);
            let scope = self.scopes.borrow_mut().pop().expect("pushed above");
            return (result, scope.joins.concat());
        };
        let outer = walk.found.take();
        walk.seen.borrow_mut().push(HashMap::new());
        let result = f();
        walk.seen.borrow_mut().pop();
        let inner = walk.found.replace(outer);
        if !inner.is_empty() {
            walk.found.borrow_mut().push(format!("EXISTS (SELECT 1 FROM {} WHERE {} AND ({}))", list.from, list.where_sql(), inner.join(" OR ")));
        }
        (result, String::new())
    }

    fn method(&self, recv: &Expr, name: &str, args: &[Expr]) -> Result<V, String> {
        let base = self.expr(recv)?;
        match name {
            "map" | "filter" | "exists" | "all" => {
                let list = match base {
                    V::List(l) => *l,
                    V::Null => return Ok(if name == "exists" { scalar("FALSE".to_string(), Kind::Bool) } else { V::Null }),
                    _ => return Err(format!("`{name}` needs a list")),
                };
                let [Expr::Ident(var), body] = args else { return Err(format!("`{name}` takes a name and an expression")) };
                let item = list.item.clone();
                let (result, joins) = self.in_lambda(&list, name == "map", || self.with_local(var, item, || self.expr(body)));
                let (result, list) = (result?, list.joined(&joins));
                match name {
                    "map" => match result {
                        // The language flattens this: a list of lists is one list.
                        V::List(inner) => Ok(V::List(Box::new(self.flatten(&list, &inner)?))),
                        other => {
                            let mut out = list;
                            out.item = other;
                            Ok(V::List(Box::new(out)))
                        }
                    },
                    "filter" => {
                        let mut out = list;
                        // A filter's condition doesn't narrow what's being looked for, or what's in a
                        // hidden record could decide whether an answer comes back.
                        if self.walk().is_none() {
                            out.wheres.push(format!("COALESCE({}, FALSE)", bool_sql(&result)?));
                        }
                        Ok(V::List(Box::new(out)))
                    }
                    "exists" => Ok(scalar(
                        format!("EXISTS (SELECT 1 FROM {} WHERE {} AND COALESCE({}, FALSE))", list.from, list.where_sql(), bool_sql(&result)?),
                        Kind::Bool,
                    )),
                    _ => Ok(scalar(
                        format!("NOT EXISTS (SELECT 1 FROM {} WHERE {} AND NOT COALESCE({}, FALSE))", list.from, list.where_sql(), bool_sql(&result)?),
                        Kind::Bool,
                    )),
                }
            }
            "size" => match base {
                V::List(l) => Ok(scalar(count_sql(&l), Kind::Number)),
                V::Scalar { sql, .. } => Ok(scalar(format!("length({sql})"), Kind::Number)),
                _ => Err("`size` needs a list or a string".to_string()),
            },
            "contains" | "startsWith" | "endsWith" | "matches" => {
                let a = single_column(&base)?;
                let [arg] = args else { return Err(format!("`{name}` takes one argument")) };
                if let (true, Expr::Str(pattern)) = (name == "matches", arg)
                    && pattern.len() > LONGEST_PATTERN
                {
                    return Err(format!("a pattern for `matches` can be at most {LONGEST_PATTERN} characters"));
                }
                let b = self.scalar_sql(arg)?;
                if name == "matches" && !matches!(arg, Expr::Str(_)) {
                    return Ok(scalar(format!("(CASE WHEN length({b}) <= {LONGEST_PATTERN} THEN {a} ~ {b} ELSE FALSE END)"), Kind::Bool));
                }
                Ok(scalar(
                    match name {
                        "contains" => format!("(position({b} in {a}) > 0)"),
                        "startsWith" => format!("starts_with({a}, {b})"),
                        "endsWith" => format!("(right({a}, length({b})) = {b})"),
                        _ => format!("({a} ~ {b})"),
                    },
                    Kind::Bool,
                ))
            }
            _ => Err(format!("`.{name}()` isn't translated yet")),
        }
    }

    fn scalar_sql(&self, e: &Expr) -> Result<String, String> {
        single_column(&self.expr(e)?)
    }

    fn boolean(&self, e: &Expr) -> Result<String, String> {
        bool_sql(&self.expr(e)?)
    }

    fn list_arg(&self, name: &str, args: &[Expr]) -> Result<Option<ListV>, String> {
        let [arg] = args else { return Err(format!("`{name}` takes one list")) };
        match self.expr(arg)? {
            V::List(l) => Ok(Some(*l)),
            V::Null => Ok(None),
            _ => Err(format!("`{name}` needs a list")),
        }
    }

    fn call(&self, name: &str, args: &[Expr]) -> Result<V, String> {
        match name {
            "today" => Ok(scalar("CURRENT_DATE".to_string(), Kind::Date)),
            "now" => Ok(scalar("CURRENT_TIMESTAMP".to_string(), Kind::Timestamp)),
            // An undo's values are worked out just before its action changes anything.
            "previous" => match args {
                [Expr::Ident(name)] => self.identifier(name),
                _ => Err("`previous` takes one property name".to_string()),
            },
            "date" => match args {
                [d] => Ok(scalar(format!("CAST({} AS date)", self.scalar_sql(d)?), Kind::Date)),
                _ => Err("`date` takes text or a timestamp".to_string()),
            },
            // The store runs in UTC, so a timestamp's day is its UTC day.
            "month" | "year" => match args {
                [d] => Ok(scalar(format!("CAST(date_trunc('{name}', CAST({} AS date)) AS date)", self.scalar_sql(d)?), Kind::Date)),
                _ => Err(format!("`{name}` takes one date")),
            },
            "money" => match args {
                [amount, currency] => Ok(V::Money { amount: self.scalar_sql(amount)?, currency: self.scalar_sql(currency)? }),
                _ => Err("`money` takes an amount and a currency".to_string()),
            },
            "record" => match args {
                [Expr::Str(s)] => {
                    let (ty, id) = s.split_once('/').ok_or("`record` takes \"Type/id\"")?;
                    // Naming a hidden record gives nothing, the same as naming one that doesn't exist.
                    // If that came back withheld, anyone could test which ids exist by guessing them. So the id
                    // passes the guard here: a hidden record's id is null, and nothing can be followed from it.
                    // When looking for hidden records, the same holds: a hidden record named here gives null to
                    // the actor, so nothing beyond it is theirs to be withheld.
                    let level = match self.mode {
                        Mode::Guarded(level) => Some(level),
                        Mode::Touched(walk) | Mode::Reach(walk) => Some(walk.level),
                        Mode::Only(_) | Mode::Full => None,
                    };
                    let id = match level {
                        _ if matches!(self.mode, Mode::Only(_)) && self.ont.object_types.contains_key(ty) => {
                            let x = self.alias("x");
                            format!("(SELECT {x}._id FROM {} {x} WHERE {x}._id = {} AND {})", table(ty), text(id), self.guard(&x))
                        }
                        Some(level) if self.ont.object_types.contains_key(ty) => {
                            let x = self.alias("x");
                            format!("(SELECT {x}._id FROM {} {x} WHERE {x}._id = {} AND {x}._level <= {level})", table(ty), text(id))
                        }
                        _ => text(id),
                    };
                    Ok(V::Rec { ty: ty.to_string(), id, alias: None })
                }
                _ => Err("`record` takes \"Type/id\"".to_string()),
            },
            "days_between" => match args {
                [a, b] => Ok(scalar(
                    format!("(CAST({} AS date) - CAST({} AS date))", self.scalar_sql(b)?, self.scalar_sql(a)?),
                    Kind::Number,
                )),
                _ => Err("`days_between` takes two dates".to_string()),
            },
            "add_days" => match args {
                [d, n] => Ok(scalar(format!("(CAST({} AS date) + CAST({} AS integer))", self.scalar_sql(d)?, self.scalar_sql(n)?), Kind::Date)),
                _ => Err("`add_days` takes a date and a number".to_string()),
            },
            "round" => match args {
                [x, d] => Ok(scalar(format!("ROUND(({})::numeric, ({})::integer)", self.scalar_sql(x)?, self.scalar_sql(d)?), Kind::Number)),
                _ => Err("`round` takes a number and digits".to_string()),
            },
            "min" | "max" => self.min_max(name, args),
            "count" | "size" => Ok(match self.list_arg(name, args)? {
                Some(l) => scalar(count_sql(&l), Kind::Number),
                None => V::Null,
            }),
            "distinct" => match self.list_arg(name, args)? {
                Some(l) => {
                    let d = self.alias("d");
                    let (item, join) = self.outside(&l.item, &d);
                    Ok(V::List(Box::new(ListV {
                        from: format!("(SELECT DISTINCT {} FROM {} WHERE {}) {d}{join}", Self::columns(&l.item, &l.item)?, l.from, l.where_sql()),
                        wheres: Vec::new(),
                        item,
                    })))
                }
                None => Ok(V::Null),
            },
            "avg" => match self.list_arg(name, args)? {
                Some(l) => Ok(scalar(
                    format!("(SELECT AVG(({})::numeric) FROM {} WHERE {})", single_column(&l.item)?, l.from, l.where_sql()),
                    Kind::Number,
                )),
                None => Ok(V::Null),
            },
            "sum" => self.sum(args),
            "reachable" => self.reachable(args),
            _ => Err(format!("`{name}()` isn't translated yet")),
        }
    }

    /// The records one step through `step` leads to from the record `id`, as a list of ids in a column `id`, and
    /// what looking for hidden records found on the way. The step is translated on its own, so nothing it
    /// joins or finds lands in the query around it.
    fn step_ids(&self, ty: &str, step: &str, id: &str) -> Result<(String, Vec<String>), String> {
        let inner = Translator {
            ont: self.ont,
            mode: self.mode,
            records: None,
            root: Some(V::Rec { ty: ty.to_string(), id: id.to_string(), alias: None }),
            locals: RefCell::new(Vec::new()),
            values: Values::new(),
            next: self.next,
            depth: self.depth + 1,
            scopes: Rc::default(),
            once: RefCell::default(),
            lambdas: Cell::new(0),
            sometimes: Cell::new(false),
            shared: None,
        };
        let walk = self.walk();
        let outer = walk.map(|w| {
            w.seen.borrow_mut().push(HashMap::new());
            w.found.take()
        });
        let value = inner.identifier(step);
        let found = match (walk, outer) {
            (Some(w), Some(outer)) => {
                w.seen.borrow_mut().pop();
                w.found.replace(outer)
            }
            _ => Vec::new(),
        };
        let sql = match value? {
            V::Rec { id, .. } => format!("SELECT {id} AS id"),
            V::List(list) => match &list.item {
                V::Rec { id, .. } => format!("SELECT {id} AS id FROM {} WHERE {}", list.from, list.where_sql()),
                _ => return Err(format!("`{step}` doesn't give records, so `reachable` can't step through it")),
            },
            V::Null => "SELECT NULL::text AS id WHERE FALSE".to_string(),
            _ => return Err(format!("`{step}` doesn't give records, so `reachable` can't step through it")),
        };
        Ok((sql, found))
    }

    /// `reachable(step, n)`: the records of this record's type that `step` leads to in one to `n` steps, each
    /// once, without this record. Each step reads only what the actor may read, so a hidden record ends its
    /// chain, and never connects two records the actor can see. When looking for hidden records, a step that
    /// leads into one anywhere along the chain counts, the chain being followed through everything.
    fn reachable(&self, args: &[Expr]) -> Result<V, String> {
        let [Expr::Ident(step), Expr::Int(n)] = args else { return Err("`reachable` takes a step's name and a number of steps".to_string()) };
        if !(1..=sepia_ontology::infer::MOST_REACHABLE_STEPS as i64).contains(n) {
            return Err(format!("`reachable` follows 1 to {} steps", sepia_ontology::infer::MOST_REACHABLE_STEPS));
        }
        let Some(V::Rec { ty, id, .. }) = self.root.clone() else { return Err("`reachable` needs a record".to_string()) };
        let (w, c, r, node, g) = (self.alias("w"), self.alias("c"), self.alias("r"), self.alias("a"), self.alias("g"));
        let (next, _) = self.step_ids(&ty, step, &format!("{w}.id"))?;
        // The chain starts at this record, at depth 0, so the step is written once. Each id comes once at each
        // depth, so a chain that goes round stops growing. Every id a step gives passes the guard before it
        // joins the chain, whatever the step is, so a hidden record never carries the chain on.
        // `OFFSET 0` has Postgres take the step from each record reached. It can't tell how few those are, and would
        // otherwise work the step out for every record there is, to match them afterwards.
        let chain = format!(
            "WITH RECURSIVE {w}(id, depth) AS (SELECT ({id})::text, 0
               UNION SELECT s.id, {w}.depth + 1 FROM {w} CROSS JOIN LATERAL ({next} OFFSET 0) s
                 JOIN {table} {g} ON {g}._id = s.id AND {guard}
               WHERE {w}.depth < {n} AND s.id IS NOT NULL)",
            table = table(&ty),
            guard = self.guard(&g),
        );
        if let Mode::Reach(walk) = self.mode {
            let (_, found) = self.step_ids(&ty, step, &format!("{c}.id"))?;
            if !found.is_empty() {
                walk.found.borrow_mut().push(format!("EXISTS ({chain} SELECT 1 FROM {w} {c} WHERE {c}.depth < {n} AND ({}))", found.join(" OR ")));
            }
        }
        Ok(V::List(Box::new(ListV {
            from: format!(
                "({chain} SELECT DISTINCT id FROM {w} WHERE depth > 0 AND id IS DISTINCT FROM {id}) {r} JOIN {} {node} ON {node}._id = {r}.id AND {}",
                table(&ty),
                self.guard(&node),
            ),
            wheres: Vec::new(),
            item: V::Rec { ty: ty.clone(), id: format!("{node}._id"), alias: Some(node) },
        })))
    }

    /// A list's money, added up or its least or most, with its amount and currency from one read where there's somewhere
    /// to keep it. Mixing currencies gives null, because conversion isn't in this version.
    fn money_over(&self, list: &ListV, aggregate: &str, amount: &str, currency: &str) -> V {
        let (from, wheres) = (&list.from, list.where_sql());
        let of = |what: &str| format!("CASE WHEN count(DISTINCT {currency}) = 1 THEN {what} END");
        let (amount, currency) = (of(&format!("{aggregate}({amount})")), of(&format!("MIN({currency})")));
        self.kept_money(&format!("SELECT {amount} AS value, {currency} AS currency FROM {from} WHERE {wheres}")).unwrap_or_else(|| V::Money {
            amount: format!("(SELECT {amount} FROM {from} WHERE {wheres})"),
            currency: format!("(SELECT {currency} FROM {from} WHERE {wheres})"),
        })
    }

    fn sum(&self, args: &[Expr]) -> Result<V, String> {
        let Some(list) = self.list_arg("sum", args)? else { return Ok(V::Null) };
        match &list.item {
            V::Money { amount, currency } => {
                Ok(self.money_over(&list, "SUM", amount, currency))
            }
            V::Null => Ok(scalar("0".to_string(), Kind::Number)),
            item => Ok(scalar(
                format!("(SELECT COALESCE(SUM({}), 0) FROM {} WHERE {})", single_column(item)?, list.from, list.where_sql()),
                Kind::Number,
            )),
        }
    }

    fn min_max(&self, name: &str, args: &[Expr]) -> Result<V, String> {
        let (aggregate, pick) = if name == "min" { ("MIN", "LEAST") } else { ("MAX", "GREATEST") };
        match args {
            [_] => {
                let Some(list) = self.list_arg(name, args)? else { return Ok(V::Null) };
                let (from, wheres) = (&list.from, list.where_sql());
                match &list.item {
                    V::Scalar { sql, kind } => Ok(scalar(format!("(SELECT {aggregate}({sql}) FROM {from} WHERE {wheres})"), *kind)),
                    V::Money { amount, currency } => Ok(self.money_over(&list, aggregate, amount, currency)),
                    V::Null => Ok(V::Null),
                    _ => Err(format!("`{name}` can't compare these")),
                }
            }
            [a, b] => match (self.expr(a)?, self.expr(b)?) {
                (V::Null, _) | (_, V::Null) => Ok(V::Null),
                (V::Money { amount: ax, currency: cx }, V::Money { amount: ay, currency: cy }) => Ok(V::Money {
                    amount: format!("(CASE WHEN {cx} = {cy} AND ({ax}) IS NOT NULL AND ({ay}) IS NOT NULL THEN {pick}({ax}, {ay}) END)"),
                    currency: format!("(CASE WHEN {cx} = {cy} THEN {cx} END)"),
                }),
                (V::Scalar { sql: x, kind }, V::Scalar { sql: y, .. }) => {
                    Ok(scalar(format!("(CASE WHEN ({x}) IS NULL OR ({y}) IS NULL THEN NULL ELSE {pick}({x}, {y}) END)"), kind))
                }
                _ => Err(format!("`{name}` can't compare these")),
            },
            _ => Err(format!("`{name}` takes one list or two values")),
        }
    }

    fn binary(&self, op: BinaryOp, l: &Expr, r: &Expr) -> Result<V, String> {
        if op == BinaryOp::In {
            let needle = self.expr(l)?;
            let V::List(list) = self.expr(r)? else { return Err("`in` needs a list".to_string()) };
            let (from, wheres) = (&list.from, list.where_sql());
            return Ok(scalar(
                match (&needle, &list.item) {
                    (_, V::Null) => "FALSE".to_string(),
                    (V::Money { amount, currency }, V::Money { amount: a, currency: c }) => {
                        format!("EXISTS (SELECT 1 FROM {from} WHERE {wheres} AND {a} = {amount} AND {c} = {currency})")
                    }
                    (needle, item) => format!("({} IN (SELECT {} FROM {from} WHERE {wheres}))", single_column(needle)?, single_column(item)?),
                },
                Kind::Bool,
            ));
        }
        let a = self.expr(l)?;
        let b = if matches!(op, BinaryOp::And | BinaryOp::Or) { self.sometimes(|| self.expr(r))? } else { self.expr(r)? };
        match op {
            BinaryOp::And => Ok(scalar(format!("({} AND {})", bool_sql(&a)?, bool_sql(&b)?), Kind::Bool)),
            BinaryOp::Or => Ok(scalar(format!("({} OR {})", bool_sql(&a)?, bool_sql(&b)?), Kind::Bool)),
            BinaryOp::Eq | BinaryOp::Ne | BinaryOp::Lt | BinaryOp::Le | BinaryOp::Gt | BinaryOp::Ge => self.compare(op, a, b),
            BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div | BinaryOp::Rem => self.arithmetic(op, a, b),
            BinaryOp::In => unreachable!("handled above"),
        }
    }

    fn compare(&self, op: BinaryOp, a: V, b: V) -> Result<V, String> {
        let symbol = match op {
            BinaryOp::Eq => "=",
            BinaryOp::Ne => "<>",
            BinaryOp::Lt => "<",
            BinaryOp::Le => "<=",
            BinaryOp::Gt => ">",
            _ => ">=",
        };
        match (&a, &b) {
            (V::Null, other) | (other, V::Null) => {
                let test = match op {
                    BinaryOp::Eq => "IS NULL",
                    BinaryOp::Ne => "IS NOT NULL",
                    _ => return Ok(scalar("NULL::boolean".to_string(), Kind::Bool)),
                };
                Ok(scalar(format!("({} {test})", null_test_sql(other)?), Kind::Bool))
            }
            (V::Money { amount: x, currency: cx }, V::Money { amount: y, currency: cy }) => {
                // Mixing currencies gives null.
                Ok(scalar(format!("(CASE WHEN {cx} = {cy} THEN {x} {symbol} {y} END)"), Kind::Bool))
            }
            (V::Rec { id: x, .. }, V::Rec { id: y, .. }) => Ok(scalar(format!("({x} {symbol} {y})"), Kind::Bool)),
            (V::Scalar { sql: x, kind: kx }, V::Scalar { sql: y, kind: ky }) => {
                // A date and a timestamp compare by the timestamp's UTC date.
                let mixed_days = matches!((kx, ky), (Kind::Date, Kind::Timestamp) | (Kind::Timestamp, Kind::Date));
                Ok(scalar(
                    if mixed_days {
                        format!("(CAST({x} AS date) {symbol} CAST({y} AS date))")
                    } else {
                        format!("({x} {symbol} {y})")
                    },
                    Kind::Bool,
                ))
            }
            _ => Err("these can't be compared".to_string()),
        }
    }

    fn arithmetic(&self, op: BinaryOp, a: V, b: V) -> Result<V, String> {
        match (&a, &b, op) {
            (V::Null, _, _) | (_, V::Null, _) => Ok(V::Null),
            (V::Money { amount: x, currency: cx }, V::Money { amount: y, currency: cy }, BinaryOp::Add | BinaryOp::Sub) => {
                let sign = if op == BinaryOp::Add { "+" } else { "-" };
                Ok(V::Money {
                    amount: format!("(CASE WHEN {cx} = {cy} THEN {x} {sign} {y} END)"),
                    currency: format!("(CASE WHEN {cx} = {cy} THEN {cx} END)"),
                })
            }
            (V::Money { amount: x, currency: cx }, V::Money { amount: y, currency: cy }, BinaryOp::Div) => {
                Ok(scalar(format!("(CASE WHEN {cx} = {cy} THEN {x} * 1.0 / NULLIF({y}, 0) END)"), Kind::Number))
            }
            (V::Money { amount, currency }, V::Scalar { sql, .. }, BinaryOp::Mul) | (V::Scalar { sql, .. }, V::Money { amount, currency }, BinaryOp::Mul) => {
                Ok(V::Money { amount: format!("({amount} * {sql})"), currency: currency.clone() })
            }
            (V::Money { amount, currency }, V::Scalar { sql, .. }, BinaryOp::Div) => {
                Ok(V::Money { amount: format!("({amount} * 1.0 / NULLIF({sql}, 0))"), currency: currency.clone() })
            }
            (V::Scalar { sql: x, kind: kx }, V::Scalar { sql: y, kind: ky }, _) => {
                if op == BinaryOp::Add && (*kx == Kind::Text || *ky == Kind::Text) {
                    return Ok(scalar(format!("({x} || {y})"), Kind::Text));
                }
                Ok(scalar(
                    match op {
                        BinaryOp::Add => format!("({x} + {y})"),
                        BinaryOp::Sub => format!("({x} - {y})"),
                        BinaryOp::Mul => format!("({x} * {y})"),
                        // Division always gives a decimal, and dividing by zero gives null.
                        BinaryOp::Div => format!("(({x})::numeric / NULLIF(({y})::numeric, 0))"),
                        _ => format!("(({x})::numeric % NULLIF(({y})::numeric, 0))"),
                    },
                    Kind::Number,
                ))
            }
            _ => Err("this arithmetic isn't translated yet".to_string()),
        }
    }
}

fn null_test_sql(value: &V) -> Result<String, String> {
    match value {
        V::Money { amount, .. } => Ok(amount.clone()),
        V::Rec { id, .. } => Ok(id.clone()),
        V::Scalar { sql, .. } => Ok(sql.clone()),
        V::Null => Ok("NULL".to_string()),
        V::List(_) => Err("a list isn't null or not null".to_string()),
    }
}

/// The value as one SQL column, for sorting and comparing. A record is its id, and money is its amount.
pub fn single_column(value: &V) -> Result<String, String> {
    match value {
        V::Scalar { sql, .. } => Ok(sql.clone()),
        V::Rec { id, .. } => Ok(id.clone()),
        V::Null => Ok("NULL".to_string()),
        V::Money { amount, .. } => Ok(amount.clone()),
        V::List(_) => Err("a list can't go here".to_string()),
    }
}

pub fn bool_sql(value: &V) -> Result<String, String> {
    match value {
        V::Scalar { sql, .. } => Ok(sql.clone()),
        V::Null => Ok("NULL::boolean".to_string()),
        _ => Err("this should be true or false".to_string()),
    }
}

fn count_sql(list: &ListV) -> String {
    format!("(SELECT count(*) FROM {} WHERE {})", list.from, list.where_sql())
}

/// SQL giving the value as JSON, ready to return to the actor. Lists are sorted, so answers don't vary.
pub fn json_sql(value: &V) -> Result<String, String> {
    match value {
        V::Null => Ok("NULL::jsonb".to_string()),
        V::Scalar { sql, kind: Kind::Text } => Ok(format!("to_jsonb(({sql})::text)")),
        V::Scalar { sql, .. } => Ok(format!("to_jsonb({sql})")),
        V::Money { amount, currency } => {
            Ok(format!("(CASE WHEN ({amount}) IS NULL THEN NULL ELSE jsonb_build_object('amount', {amount}, 'currency', {currency}) END)"))
        }
        V::Rec { ty, id, .. } => Ok(format!("(CASE WHEN ({id}) IS NULL THEN NULL ELSE to_jsonb({}::text || '/' || ({id})) END)", text(ty))),
        V::List(list) => {
            let item = json_sql(&list.item)?;
            Ok(format!("(SELECT COALESCE(jsonb_agg({item} ORDER BY {item}), '[]'::jsonb) FROM {} WHERE {})", list.from, list.where_sql()))
        }
    }
}

/// The first few items of a list as JSON, sorted, without fetching them all.
pub fn first_sql(list: &ListV, first: usize) -> Result<String, String> {
    Ok(format!(
        "(SELECT COALESCE(jsonb_agg(p.v), '[]'::jsonb) FROM (SELECT {} AS v FROM {} WHERE {} ORDER BY 1 LIMIT {first}) p)",
        json_sql(&list.item)?,
        list.from,
        list.where_sql(),
    ))
}

/// How many records a list holds, and the first few.
pub fn preview_sql(list: &ListV, first: usize) -> Result<(String, String), String> {
    Ok((count_sql(list), first_sql(list, first)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A supplier whose score is made of a count, and is read by two more functions.
    fn model() -> Ontology {
        let yaml = r#"
language: "0.1"
security: { levels: [internal] }
object_types:
  Supplier:
    meaning: "Who we buy from."
    title: name
    properties:
      name: { type: string, required: true, meaning: "Their name." }
    links:
      orders: { to: Order, cardinality: many, inverse: supplier, meaning: "What we ordered." }
    functions:
      late: { returns: integer, expression: "size(orders.filter(o, o.is_late))", meaning: "How many orders are late." }
      score: { returns: decimal, expression: "late * 2 + 1", meaning: "How they do." }
      tier: { returns: string, expression: "score >= 25 ? (score >= 45 ? 'Critical' : 'Important') : 'Minor'", meaning: "How much they matter." }
      careful: { returns: integer, expression: "name == 'x' ? late + late : 0", meaning: "Counted for one name only." }
    security: { read: { level: internal } }
  Order:
    meaning: "Something we ordered."
    title: name
    properties:
      name: { type: string, required: true, meaning: "Its name." }
      is_late: { type: boolean, meaning: "Whether it's late." }
    links:
      supplier: { to: Supplier, cardinality: one, inverse: orders, meaning: "Who it's from." }
    security: { read: { level: internal } }
"#;
        let mut said = Default::default();
        let value = sepia_ontology::load::parse_yaml(yaml, "ontology", &mut said).expect("the model is YAML");
        sepia_ontology::load::ontology(&value, &mut said)
    }

    fn root() -> V {
        V::Rec { ty: "Supplier".into(), id: "r._id".into(), alias: Some("r".into()) }
    }

    fn sql(value: &V) -> String {
        single_column(value).unwrap()
    }

    #[test]
    fn what_an_expression_mentions_twice_is_worked_out_once() {
        let (ont, next) = (model(), Cell::new(0));
        let translated = |source: &str| sql(&Translator::new(&ont, Mode::Guarded(0), Some(root()), &next).translate(source).unwrap());
        assert_eq!(translated("tier").matches("count(*)").count(), 1);
        assert_eq!(translated("score > 1 ? score : 0").matches("count(*)").count(), 1);
        // What only one branch reads isn't worked out ahead of the condition.
        let careful = translated("careful");
        assert!(careful.starts_with("(CASE"), "{careful}");
    }

    #[test]
    fn a_pages_columns_share_what_they_are_made_of() {
        let (ont, next, shared) = (model(), Cell::new(0), Shared::default());
        let column = |source: &str| sql(&Translator::new(&ont, Mode::Guarded(0), Some(root()), &next).sharing(&shared).translate(source).unwrap());
        let columns = [column("score"), column("tier"), column("late")].concat();
        assert_eq!(columns.matches("count(*)").count(), 0, "{columns}");
        assert_eq!(shared.sql().matches("count(*)").count(), 1, "{}", shared.sql());
        // What's worked out already is read from there in a branch too.
        column("careful");
        assert_eq!(shared.sql().matches("count(*)").count(), 1, "{}", shared.sql());
        // What only a branch reads isn't worked out for every record.
        let alone = Shared::default();
        Translator::new(&ont, Mode::Guarded(0), Some(root()), &next).sharing(&alone).translate("careful").unwrap();
        assert!(alone.sql().contains("(SELECT (CASE"), "{}", alone.sql());
    }
}
