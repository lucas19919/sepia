//! Governed views: what a firm's own BI reads over SQL, as a service account, through the guard. Nothing is
//! declared for them. Each type a service account may read is a view, and each metric it may read is a view of one row.
//!
//! - A type's view has a row for each record the account may read, and a column for each property, `one` link and
//!   record function it may read. What it can't read isn't a column at all. A money value is two columns, its amount
//!   and `NAME_currency`. A link gives the linked record's id, which is the `id` of that type's view.
//! - A value withheld in one row, because it follows a link into a record the account can't read, is null there, and
//!   that row's `withheld` column names it, so a null never stands for withheld without saying so.
//! - A metric's view counts only what the account may read. Grouping is left to the BI tool, over the types' views.
//! - Text isn't marked as untrusted here, because a BI tool isn't a model and doesn't take instructions.
//!
//! `governed_views` says which views there are and their columns. `view` reads one, and only the SQL server can ask
//! for it, because its rows go straight to the client's session as COPY text rather than back in the answer. Its audit
//! line names the view and its columns, and says how many rows it gave with a SHA-256 of their ids, in order. The ids
//! themselves are listed only when there are `MOST_LISTED` or fewer.

use super::*;
use crate::actors::Actor;
use sepia_ontology::check::Need;
use sha2::{Digest, Sha256};
use std::collections::{BTreeSet, HashMap};
use std::io::BufRead;

/// A view that gives more rows than this keeps only their count and hash in its audit line, not each id.
pub const MOST_LISTED: usize = 1_000;

/// Rows are passed on in pieces about this big.
const PIECE: usize = 64 * 1024;

/// Where one column of a view comes from.
#[derive(Clone)]
enum Source {
    Id,
    Title,
    /// A property, link or record function, by name. `currency` is a money value's second column.
    Member { name: String, currency: bool, link_to: Option<String> },
    Withheld,
    /// A metric's value, and for money its currency.
    Value { currency: bool },
}

#[derive(Clone)]
struct ViewColumn {
    name: String,
    sql_type: &'static str,
    source: Source,
    /// Whether the account may read it now. A column it can't read isn't in its view, and is only known here so a
    /// session whose clearance has dropped since it signed in reads it as withheld rather than failing.
    readable: bool,
}

enum Shape {
    Records { ty: String, columns: Vec<ViewColumn> },
    Metric { metric: String, columns: Vec<ViewColumn> },
}

impl Shape {
    fn columns(&self) -> &[ViewColumn] {
        match self {
            Shape::Records { columns, .. } | Shape::Metric { columns, .. } => columns,
        }
    }
}

/// How a value of this type is kept in a SQL column, or `None` if it isn't one: lists aren't columns yet.
fn sql_type(ty: &Ty) -> Option<&'static str> {
    match ty {
        Ty::Bool => Some("boolean"),
        Ty::Int => Some("bigint"),
        Ty::Dec => Some("numeric"),
        Ty::Str | Ty::Text | Ty::Enum(_) | Ty::Rec(_) => Some("text"),
        Ty::Date => Some("date"),
        Ty::Timestamp => Some("timestamptz"),
        Ty::Money => Some("numeric"),
        Ty::Place => Some("text"),
        Ty::Any | Ty::Null | Ty::List(_) => None,
    }
}

/// A value as COPY's text format writes it.
fn copy_text(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for c in value.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            other => out.push(other),
        }
    }
    out
}

/// A field of COPY's text format read back, or `None` for null.
fn copy_field(field: &[u8]) -> Option<String> {
    if field == b"\\N" {
        return None;
    }
    let text = String::from_utf8_lossy(field);
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('t') => out.push('\t'),
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some(other) => out.push(other),
            None => {}
        }
    }
    Some(out)
}

fn not_a_service() -> Refusal {
    Refusal::new(
        "services_only",
        "Only a service account reads governed views.",
        "Make a BI connection in Build's Data, under External tools, and connect as it.",
    )
}

fn no_such_view(name: &str) -> Refusal {
    Refusal::new("not_found", format!("There's no governed view `{name}` that you can read."), "Look in the views your SQL client lists.")
}

impl<'a> Engine<'a> {
    /// The governed views a service account may read, each with its columns and their SQL types.
    /// `user`, when given, is the account the client says it is, which has to be the secret's.
    pub(crate) fn governed_views(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        if args.get("user").and_then(Value::as_str).is_some_and(|user| user != call.actor.id) {
            return Err(Refusal::new("wrong_account", "That name and secret don't match an account that can sign in here.", "Sign in with the service account's id as the user, and its secret as the password."));
        }
        if call.actor.kind != "service" {
            return Err(not_a_service());
        }
        let mut views = Vec::new();
        let names: Vec<String> = self.compiled.ontology.object_types.keys().cloned().collect();
        for ty in &names {
            if let Some(shape) = self.shape(call, ty) {
                views.push(self.describe_view(ty, &shape));
            }
            let t = self.object_type(ty).expect("listed above");
            let metrics: Vec<String> = t.functions.iter().filter(|(_, f)| f.over == "set").map(|(name, _)| format!("{ty}_{name}")).collect();
            for name in metrics {
                if let Some(shape) = self.shape(call, &name) {
                    views.push(self.describe_view(&name, &shape));
                }
            }
        }
        Ok(json!({ "views": views }))
    }

    /// What a BI connection at `level` and `compartments` would see, for a data manager making one in Build's External
    /// tools: each type's view, the columns it would have of those the manager may read, and the ones it wouldn't, by
    /// name. A type it couldn't read is only counted. The manager may read everything, so nothing named here is above
    /// them.
    pub(crate) fn governed_preview(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        if call.actor.via.is_some() || !crate::manager::may_manage(self, call.actor) {
            return Err(Refusal::new("not_a_manager", "Only whoever looks after the data makes a BI connection.", "Ask a data manager to connect the tool."));
        }
        let ontology = &self.compiled.ontology;
        let level = string_arg(args, "level")?;
        let Some(level) = ontology.levels.iter().position(|l| l == level) else {
            return Err(Refusal::new("bad_level", format!("`{level}` isn't a level."), format!("The levels are {}.", ontology.levels.join(", "))));
        };
        let mut compartments = BTreeSet::new();
        for c in args.get("compartments").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
            if !ontology.compartments.iter().any(|known| known == c) {
                return Err(Refusal::new("bad_compartment", format!("`{c}` isn't a compartment."), format!("The compartments are {}.", ontology.compartments.join(", "))));
            }
            compartments.insert(c.to_string());
        }
        let account = Actor { id: "preview".to_string(), kind: "service".to_string(), works_for: None, via: None, clearance: Need { level, compartments } };
        let as_account = Call::new(&account);
        let mut types = Vec::new();
        let mut hidden = 0;
        let names: Vec<String> = ontology.object_types.keys().cloned().collect();
        for ty in &names {
            let Some(theirs) = self.shape(call, ty) else { continue };
            let mine: Vec<&str> = theirs.columns().iter().filter(|c| c.readable).map(|c| c.name.as_str()).collect();
            match self.shape(&as_account, ty) {
                None => hidden += 1,
                Some(shape) => {
                    let sees: BTreeSet<&str> = shape.columns().iter().filter(|c| c.readable).map(|c| c.name.as_str()).collect();
                    let withheld: Vec<&str> = mine.iter().copied().filter(|c| !sees.contains(c)).collect();
                    types.push(json!({ "type": ty, "view": ty, "columns": sees.len(), "of": mine.len(), "withheld": withheld }));
                }
            }
        }
        Ok(json!({ "types": types, "hidden": hidden }))
    }

    fn describe_view(&self, name: &str, shape: &Shape) -> Value {
        let columns: Vec<Value> = shape.columns().iter().filter(|c| c.readable).map(|c| json!({ "name": c.name, "type": c.sql_type })).collect();
        match shape {
            Shape::Records { ty, .. } => json!({ "name": name, "kind": "records", "type": ty, "columns": columns }),
            Shape::Metric { metric, .. } => json!({ "name": name, "kind": "metric", "metric": metric, "columns": columns }),
        }
    }

    /// A view's columns, each marked with whether the actor may read it now, or `None` if it isn't a view the actor
    /// may read at all.
    fn shape(&self, call: &Call<'_>, name: &str) -> Option<Shape> {
        if let Some(t) = self.object_type(name) {
            if !self.can_read_type(call.actor, name) {
                return None;
            }
            return Some(Shape::Records { ty: name.to_string(), columns: self.record_columns(call, name, t) });
        }
        // A metric's view is named after its type and function, as `Order_total_spend`. A type's name has no `_` in it
        // where it matters: the longest type name that fits wins.
        let (ty, function) = self
            .compiled
            .ontology
            .object_types
            .iter()
            .filter_map(|(ty, t)| name.strip_prefix(ty.as_str()).and_then(|rest| rest.strip_prefix('_')).and_then(|f| t.functions.get(f).filter(|f| f.over == "set").map(|_| (ty.clone(), f.to_string()))))
            .max_by_key(|(ty, _)| ty.len())?;
        if !self.can_read_type(call.actor, &ty) || !call.actor.clearance.covers(&self.checker.member_need(&ty, &function)) {
            return None;
        }
        let Mem::Function(returns, true) = self.checker.member(&ty, &function) else { return None };
        let sql = sql_type(&returns).filter(|_| !matches!(returns, Ty::Rec(_)))?;
        let mut columns = vec![ViewColumn { name: "value".into(), sql_type: sql, source: Source::Value { currency: false }, readable: true }];
        if returns == Ty::Money {
            columns.push(ViewColumn { name: "currency".into(), sql_type: "text", source: Source::Value { currency: true }, readable: true });
        }
        Some(Shape::Metric { metric: format!("{ty}.{function}"), columns })
    }

    fn record_columns(&self, call: &Call<'_>, ty: &str, t: &ObjectType) -> Vec<ViewColumn> {
        let readable = |name: &str| self.check(ty, name).map(|checked| self.covers(call.actor, ty, &checked.reads)).unwrap_or(false);
        let mut members: Vec<ViewColumn> = Vec::new();
        let mut add = |name: &str, ty_of: Ty, link_to: Option<String>| {
            let Some(sql) = sql_type(&ty_of) else { return };
            let can = readable(name);
            members.push(ViewColumn { name: name.to_string(), sql_type: sql, source: Source::Member { name: name.to_string(), currency: false, link_to: link_to.clone() }, readable: can });
            if ty_of == Ty::Money {
                members.push(ViewColumn { name: format!("{name}_currency"), sql_type: "text", source: Source::Member { name: name.to_string(), currency: true, link_to: None }, readable: can });
            }
        };
        for name in t.properties.keys() {
            if let Mem::Property(ty_of) = self.checker.member(ty, name) {
                add(name, ty_of, None);
            }
        }
        let inverses: Vec<String> = self.checker.inverses.get(ty).map(|m| m.keys().cloned().collect()).unwrap_or_default();
        for name in t.links.keys().chain(inverses.iter()) {
            if let Mem::One(target) = self.checker.member(ty, name) {
                add(name, Ty::Rec(target.clone()), Some(target));
            }
        }
        for (name, f) in &t.functions {
            if f.over == "set" {
                continue;
            }
            if let Mem::Function(ty_of, false) = self.checker.member(ty, name) {
                let link_to = match &ty_of {
                    Ty::Rec(target) => Some(target.clone()),
                    _ => None,
                };
                add(name, ty_of, link_to);
            }
        }
        // `id`, `title` and `withheld` are every view's own, unless the model already has a member by that name, in
        // which case theirs starts with `_`.
        let taken: BTreeSet<String> = members.iter().map(|c| c.name.clone()).collect();
        let own = |name: &str| {
            let mut name = name.to_string();
            while taken.contains(&name) {
                name.insert(0, '_');
            }
            name
        };
        let mut columns = vec![
            ViewColumn { name: own("id"), sql_type: "text", source: Source::Id, readable: true },
            ViewColumn { name: own("title"), sql_type: "text", source: Source::Title, readable: readable(&t.title) },
        ];
        columns.extend(members);
        columns.push(ViewColumn { name: own("withheld"), sql_type: "text[]", source: Source::Withheld, readable: true });
        columns
    }

    /// Reads a governed view for the SQL server, which gives the columns its session's table has, in order. Its rows go
    /// to the call's `copy` as COPY text.
    pub(crate) fn view(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        if call.actor.kind != "service" {
            return Err(not_a_service());
        }
        if call.copy.is_none() {
            return Err(Refusal::new("sql_only", "A governed view is read over SQL.", "Connect a SQL client to `sepia-engine sql`, as a service account."));
        }
        let name = string_arg(args, "name")?;
        let shape = self.shape(call, name).ok_or_else(|| no_such_view(name))?;
        let asked: Vec<String> = match args.get("columns").and_then(Value::as_array) {
            Some(list) => list.iter().filter_map(Value::as_str).map(str::to_string).collect(),
            None => shape.columns().iter().filter(|c| c.readable).map(|c| c.name.clone()).collect(),
        };
        let mut columns = Vec::new();
        for column in &asked {
            let found = shape.columns().iter().find(|c| &c.name == column).cloned().ok_or_else(|| {
                Refusal::new("unknown_column", format!("The view `{name}` has no column `{column}` now."), "The model has changed since you connected. Connect again.")
            })?;
            if !found.readable {
                call.withheld.push(format!("{name}.{column}"));
            }
            columns.push(found);
        }
        let given: Vec<&str> = columns.iter().filter(|c| c.readable).map(|c| c.name.as_str()).collect();
        let (rows, listed) = match &shape {
            Shape::Records { ty, .. } => self.copy_records(call, ty, &columns)?,
            Shape::Metric { metric, .. } => (self.copy_metric(call, metric, &columns)?, true),
        };
        call.disclosed = Some(match &call.disclosed {
            Some(found) => {
                let mut found = found.clone();
                found["view"] = json!(name);
                found["columns"] = json!(given);
                found
            }
            None => json!({ "view": name, "columns": given, "rows": rows, "ids_listed": listed }),
        });
        Ok(json!({ "view": name, "columns": given, "rows": rows, "counts_only_what_you_may_read": true }))
    }

    /// Streams a type's view. Returns how many rows it gave, and whether their ids are listed in the audit line.
    fn copy_records(&mut self, call: &mut Call<'_>, ty: &str, columns: &[ViewColumn]) -> Result<(u64, bool), Refusal> {
        let t = self.object_type(ty).expect("its shape was found");
        let level = call.actor.clearance.level;
        let root = Self::root(ty, "r");
        // The inner select works each value out once, with whether it reaches a hidden record. The outer one nulls
        // what's withheld and names it.
        let joins = Joins::default();
        let mut inner = vec!["r._id AS id".to_string()];
        let mut outer = Vec::new();
        let mut withheld = Vec::new();
        let mut reached: HashMap<String, String> = HashMap::new();
        let mut link_fields = Vec::new();
        for (at, column) in columns.iter().enumerate() {
            let alias = format!("c{at}");
            match &column.source {
                Source::Id => outer.push("s.id".to_string()),
                Source::Withheld => outer.push(format!("array_remove(ARRAY[{}]::text[], NULL)", if withheld.is_empty() { "NULL".to_string() } else { withheld.join(", ") })),
                _ if !column.readable => {
                    outer.push(format!("NULL::{}", column.sql_type));
                    withheld.push(text(&column.name));
                }
                Source::Title | Source::Member { .. } => {
                    let (expression, currency) = match &column.source {
                        Source::Member { name, currency, link_to } => {
                            if let Some(target) = link_to {
                                link_fields.push((at, target.clone()));
                            }
                            (name.as_str(), *currency)
                        }
                        _ => (t.title.as_str(), false),
                    };
                    let value = self.joined(call, ty, &joins).translate(expression).map_err(cant_translate)?;
                    let sql = match (&value, currency) {
                        (V::Null, _) => "NULL".to_string(),
                        (V::Scalar { sql, .. }, false) => sql.clone(),
                        (V::Money { amount, .. }, false) => amount.clone(),
                        (V::Money { currency, .. }, true) => currency.clone(),
                        (V::Rec { id, .. }, false) => id.clone(),
                        _ => return Err(cant_translate(format!("`{expression}` doesn't fit a column"))),
                    };
                    inner.push(format!("({sql})::{} AS {alias}", column.sql_type));
                    let hidden = match reached.get(expression) {
                        Some(hidden) => Some(hidden.clone()),
                        None => {
                            let found = reach_sql(&self.compiled.ontology, level, &call.hidden, root.clone(), expression, &self.next).map_err(cant_translate)?;
                            if let Some(found) = &found {
                                let hidden = format!("h{at}");
                                inner.push(format!("{found} AS {hidden}"));
                                reached.insert(expression.to_string(), hidden.clone());
                                Some(hidden)
                            } else {
                                None
                            }
                        }
                    };
                    match hidden {
                        Some(hidden) => {
                            outer.push(format!("CASE WHEN s.{hidden} THEN NULL ELSE s.{alias} END"));
                            withheld.push(format!("CASE WHEN s.{hidden} THEN {} END", text(&column.name)));
                        }
                        None => outer.push(format!("s.{alias}")),
                    }
                }
                Source::Value { .. } => return Err(cant_translate("a metric's column in a type's view".to_string())),
            }
        }
        // A view always has an id first, so its rows can be counted and hashed by it.
        if !matches!(columns.first().map(|c| &c.source), Some(Source::Id)) {
            return Err(Refusal::new("bad_columns", "A view's columns start with its id.", "Connect again, so your session's views are made afresh."));
        }
        let sql = format!(
            "COPY (SELECT {} FROM (SELECT {} FROM {} r{} WHERE r._level <= {level} OFFSET 0) s ORDER BY s.id) TO STDOUT",
            outer.join(", "),
            inner.join(", "),
            table(ty),
            joins.sql(),
        );
        let withheld_at = columns.iter().position(|c| matches!(c.source, Source::Withheld));
        let sink = call.copy.as_mut().expect("checked by `view`");
        let mut reader = self.client.copy_out(sql.as_str())?;
        let mut hash = Sha256::new();
        let mut rows = 0u64;
        let mut records = Vec::new();
        let mut with_withheld = 0u64;
        let mut piece = Vec::with_capacity(PIECE + 1024);
        let mut line = Vec::new();
        loop {
            line.clear();
            let read = reader.read_until(b'\n', &mut line).map_err(|_| Refusal::new("cant_run", "The view stopped part way through.", "Try again."))?;
            if read == 0 {
                break;
            }
            let body = line.strip_suffix(b"\n").unwrap_or(&line);
            let fields: Vec<&[u8]> = body.split(|b| *b == b'\t').collect();
            let id = copy_field(fields[0]).unwrap_or_default();
            hash.update(id.as_bytes());
            hash.update(b"\n");
            rows += 1;
            if rows as usize <= MOST_LISTED {
                records.push(format!("{ty}/{id}"));
                for (at, target) in &link_fields {
                    if let Some(linked) = fields.get(*at).and_then(|f| copy_field(f)) {
                        records.push(format!("{target}/{linked}"));
                    }
                }
            }
            if withheld_at.and_then(|at| fields.get(at)).is_some_and(|f| *f != b"{}") {
                with_withheld += 1;
            }
            piece.extend_from_slice(&line);
            if piece.len() >= PIECE {
                sink(&piece).map_err(|_| gone())?;
                piece.clear();
            }
        }
        if !piece.is_empty() {
            sink(&piece).map_err(|_| gone())?;
        }
        drop(reader);
        let listed = rows as usize <= MOST_LISTED;
        if listed {
            call.records.extend(records);
        }
        let ids_sha256: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
        call.disclosed = Some(json!({ "rows": rows, "ids_sha256": ids_sha256, "ids_listed": listed, "rows_with_withheld": with_withheld }));
        Ok((rows, listed))
    }

    /// Writes a metric's one row.
    fn copy_metric(&mut self, call: &mut Call<'_>, metric: &str, columns: &[ViewColumn]) -> Result<u64, Refusal> {
        let result = self.metric(call, &json!({ "name": metric }))?;
        let value = &result["value"];
        let field = |v: &Value| match v {
            Value::Null => "\\N".to_string(),
            Value::String(s) => copy_text(s),
            Value::Object(_) => "\\N".to_string(),
            other => copy_text(&other.to_string()),
        };
        let fields: Vec<String> = columns
            .iter()
            .map(|c| match c.source {
                _ if !c.readable => "\\N".to_string(),
                Source::Value { currency: false } if value.get("amount").is_some() => field(&value["amount"]),
                Source::Value { currency: false } => field(value),
                Source::Value { currency: true } => field(&value["currency"]),
                _ => "\\N".to_string(),
            })
            .collect();
        let line = format!("{}\n", fields.join("\t"));
        let sink = call.copy.as_mut().expect("checked by `view`");
        sink(line.as_bytes()).map_err(|_| gone())?;
        Ok(1)
    }
}

fn gone() -> Refusal {
    Refusal::new("client_gone", "The SQL client stopped reading before the view was all sent.", "Run the query again.")
}

/// The tools this answers, as the toolkit lists and runs them (see `crate::tools::Tool`).
pub(crate) const TOOLS: &[Tool] = &[
    Tool::unlisted("governed_views", |e, c, a| e.governed_views(c, a)),
    Tool::unlisted("view", |e, c, a| e.view(c, a)),
    Tool::unlisted("governed_preview", |e, c, a| e.governed_preview(c, a)),
];
