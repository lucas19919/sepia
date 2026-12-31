//! What an action does to the store. The engine runs actions, and the worker finishes the ones that call
//! another system, so both use this. Nothing here knows who's asking: the engine checks that first, and
//! `allowed_if` and effects are worked out on the full data, so the actor only learns whether they passed.

pub mod evidence;
pub mod flags;

use indexmap::IndexMap;
use postgres::GenericClient;
use postgres::types::Type;
use sepia_ontology::Compiled;
use sepia_ontology::check::{Checker, Mem};
use sepia_ontology::infer::{Read, Scope, Ty};
use sepia_ontology::model::{Action, Effect, ObjectType, Param, Property, Raise, Undo};
use sepia_query::{Kind, Mode, Translator, V, Values, bool_sql, json_sql, raised_sql, single_column};
use sepia_schema::{apply_levels_to, changed_since, columns_of, ident, table, text};
use serde_json::{Map, Value, json};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap};

/// Why an action can't go ahead. `rule` names an invariant it would break, for the engine to explain if
/// the actor may read that rule.
#[derive(Debug)]
pub enum Problem {
    Refused { code: String, message: String, fix: String, rule: Option<(String, String)> },
    Store(postgres::Error),
}

impl Problem {
    pub fn refused(code: &str, message: impl Into<String>, fix: impl Into<String>) -> Self {
        Problem::Refused { code: code.into(), message: message.into(), fix: fix.into(), rule: None }
    }

    /// The search index couldn't follow a change of levels. What the store said stays out of the message.
    fn index_behind() -> Self {
        Self::refused("search_index", "The search index couldn't follow this change, so nothing changed.", "Try again, and tell whoever runs Sepia if it keeps happening.")
    }

    fn cant_translate(why: String) -> Self {
        Self::refused("cant_translate", format!("This can't be worked out yet: {why}."), "Tell whoever runs Sepia.")
    }
}

impl std::fmt::Display for Problem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Problem::Refused { message, .. } => write!(f, "{message}"),
            // The database's own message can quote a stored value, so only its code goes anywhere.
            Problem::Store(error) => match error.code() {
                Some(code) => write!(f, "the store failed with SQLSTATE {}", code.code()),
                None => write!(f, "the store failed"),
            },
        }
    }
}

impl From<postgres::Error> for Problem {
    fn from(error: postgres::Error) -> Self {
        Problem::Store(error)
    }
}

/// One action on one record, with its parameters worked out.
pub struct Target<'r> {
    pub ty: &'r str,
    pub id: Option<&'r str>,
    pub name: &'r str,
    pub action: &'r Action,
    pub values: Values,
}

/// A saved run, as much as finishing it needs.
pub struct Run {
    pub id: i64,
    pub ty: String,
    pub object_id: Option<String>,
    pub action: String,
    pub params: Value,
}

pub const RUN_FIELDS: &str = "id, object_type, object_id, action, params";

impl Run {
    pub fn from_row(row: &postgres::Row) -> Self {
        Self { id: row.get(0), ty: row.get(1), object_id: row.get(2), action: row.get(3), params: row.get(4) }
    }

    /// Its record may have been merged into another while it waited, and an old ID still finds that one.
    pub fn follow_merges<C: GenericClient>(&mut self, client: &mut C) -> Result<(), Problem> {
        if let Some(id) = &self.object_id {
            let merged = client.query_opt("SELECT into_id FROM sepia.merges WHERE object_type = $1 AND from_id = $2", &[&self.ty, id])?;
            if let Some(row) = merged {
                self.object_id = Some(row.get(0));
            }
        }
        Ok(())
    }
}

pub struct Acting<'a> {
    pub compiled: &'a Compiled,
    pub checker: &'a Checker<'a>,
    next: Cell<usize>,
    later: Option<&'a RefCell<Later>>,
}

/// What an import's rows leave to be done once for them all, in the same transaction ([`Later::finish`]).
#[derive(Default)]
pub struct Later {
    /// Each record made, and its level where no rule could raise it.
    made: HashMap<(String, String), Option<usize>>,
    done: Vec<i64>,
    new: Vec<New>,
}

/// A record worked out but not written yet ([`Acting::make`]).
struct New {
    id: String,
    /// What its columns are set to, as SQL, in the order its action sets them.
    values: Vec<String>,
    /// Each link it's made with, and the id at the far end.
    links: Vec<(String, String)>,
}

impl Later {
    /// The level a record was just made at, if that's known without asking the store.
    pub fn level_of(&self, object: &str) -> Option<usize> {
        let (ty, id) = object.split_once('/')?;
        *self.made.get(&(ty.to_string(), id.to_string()))?
    }

    /// Checks the records made against their rules, so their signals don't wait for the next sync, and marks the runs
    /// that made them done. One whose row was undone since isn't there any more, and is passed over.
    pub fn finish<C: GenericClient>(self, client: &mut C, compiled: &Compiled, checker: &Checker<'_>) -> Result<(), Problem> {
        flags::refresh_records(client, compiled, checker, self.made.into_keys())?;
        if !self.done.is_empty() {
            client.execute_typed("UPDATE sepia.runs SET state = 'done', finished_at = now() WHERE id = ANY($1)", &[(&self.done, Type::INT8_ARRAY)])?;
        }
        Ok(())
    }
}

fn scalar(sql: String, kind: Kind) -> V {
    V::Scalar { sql, kind }
}

fn root(ty: &str) -> V {
    V::Rec { ty: ty.to_string(), id: "r._id".to_string(), alias: Some("r".to_string()) }
}

fn is_date(text: &str) -> bool {
    let b = text.as_bytes();
    b.len() == 10 && b[4] == b'-' && b[7] == b'-' && b.iter().enumerate().all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit())
}

/// Where a value goes in an enum, its bare name is that value, even if a member is called the same.
fn is_enum_name(p: &Property, expression: &str) -> bool {
    p.ty == "enum" && p.values.iter().any(|v| v == expression.trim())
}

/// A property's current value as JSON.
fn property_json(name: &str, p: &Property) -> String {
    if p.ty == "money" {
        format!(
            "CASE WHEN r.{a} IS NULL THEN NULL ELSE jsonb_build_object('amount', r.{a}, 'currency', r.{c}) END",
            a = ident(&format!("{name}__amount")),
            c = ident(&format!("{name}__currency")),
        )
    } else {
        format!("to_jsonb(r.{})", ident(name))
    }
}

/// Writes one value into a property's columns.
fn assignments(name: &str, p: &Property, value: &V) -> Result<Vec<(String, String)>, Problem> {
    let columns = columns_of(name, p);
    let mismatch = || Problem::cant_translate(format!("the value for `{name}` doesn't fit it"));
    Ok(match value {
        V::Null => columns.iter().map(|(c, _)| (ident(c), "NULL".to_string())).collect(),
        V::Money { amount, currency } if p.ty == "money" => vec![(ident(&columns[0].0), format!("({amount})::numeric")), (ident(&columns[1].0), format!("({currency})::text"))],
        V::List(_) if p.ty == "list" => vec![(ident(&columns[0].0), json_sql(value).map_err(Problem::cant_translate)?)],
        V::Money { .. } | V::List(_) => return Err(mismatch()),
        other if p.ty != "money" => {
            let (column, kind) = &columns[0];
            vec![(ident(column), format!("({})::{kind}", single_column(other).map_err(Problem::cant_translate)?))]
        }
        _ => return Err(mismatch()),
    })
}

/// The run in the id of the record it made (`made_id`), which is `made` where this goes.
const RUN_OF_ID: &str = "split_part(substr(made, 7), '-', 1)::bigint";

/// The parameter an expression is, if it's nothing but one.
fn given_record(expression: &str) -> Option<&str> {
    expression.trim().strip_prefix("params.")
}

/// Each value a record is made with, by its name, as rows its history is written from.
fn named_values(t: &ObjectType, set: &IndexMap<String, String>) -> Vec<String> {
    set.keys().filter_map(|name| Some(format!("({}, {})", text(name), property_json(name, t.properties.get(name)?)))).collect()
}

fn ids_of<C: GenericClient>(client: &mut C, sql: &str) -> Result<BTreeSet<String>, Problem> {
    Ok(client.query_typed(sql, &[])?.iter().map(|r| r.get(0)).collect())
}

/// The id of a record a run makes, by the effect's place in its action.
fn made_id(run: i64, index: usize) -> String {
    format!("sepia:{run}-{index}")
}

/// What a record's history says when it was deleted: its values went to nothing in the same run, and this was set.
pub const DELETED: &str = "_deleted";

fn writes_history<C: GenericClient>(client: &mut C, ty: &str, id: &str, property: &str, old: &Value, new: &Value, run: i64) -> Result<(), Problem> {
    let (old, new) = (Some(old).filter(|v| !v.is_null()), Some(new).filter(|v| !v.is_null()));
    client.execute_typed(
        "INSERT INTO sepia.history (object_type, object_id, property, old_value, new_value, source, run_id, at) VALUES ($1, $2, $3, $4, $5, 'action', $6, now())",
        &[(&ty, Type::TEXT), (&id, Type::TEXT), (&property, Type::TEXT), (&old, Type::JSONB), (&new, Type::JSONB), (&run, Type::INT8)],
    )?;
    Ok(())
}

impl<'a> Acting<'a> {
    pub fn new(compiled: &'a Compiled, checker: &'a Checker<'a>) -> Self {
        Self { compiled, checker, next: Cell::new(0), later: None }
    }

    /// Leaves what can be done once for many runs to whoever holds `later`.
    pub fn leaving(mut self, later: Option<&'a RefCell<Later>>) -> Self {
        self.later = later;
        self
    }

    fn object_type(&self, ty: &str) -> Result<&'a ObjectType, Problem> {
        let compiled = self.compiled;
        compiled.ontology.object_types.get(ty).ok_or_else(|| Problem::cant_translate(format!("`{ty}` isn't in this model")))
    }

    /// The action a saved run is for, if the model still has it.
    pub fn action_of(&self, ty: &str, name: &str) -> Option<&'a Action> {
        let compiled = self.compiled;
        compiled.ontology.object_types.get(ty)?.actions.get(name)
    }

    fn is_object_type(&self, ty: &str) -> bool {
        self.compiled.ontology.object_types.contains_key(ty)
    }

    /// A value from outside as SQL. Everything goes through here, so nothing an actor sends becomes SQL.
    fn literal(&self, ty: &str, value: &Value) -> Result<V, String> {
        Ok(match ty {
            "string" | "text" | "enum" => scalar(text(value.as_str().ok_or("it needs text")?), Kind::Text),
            "integer" => scalar(format!("({})", value.as_i64().ok_or("it needs a whole number")?), Kind::Number),
            "decimal" => {
                let Value::Number(n) = value else { return Err("it needs a number".to_string()) };
                scalar(format!("({n})"), Kind::Number)
            }
            "boolean" => scalar(if value.as_bool().ok_or("it needs true or false")? { "TRUE" } else { "FALSE" }.to_string(), Kind::Bool),
            "date" => {
                let day = value.as_str().filter(|s| is_date(s)).ok_or("it needs a date, written 2026-07-01")?;
                scalar(format!("CAST({} AS date)", text(day)), Kind::Date)
            }
            "timestamp" => scalar(format!("CAST({} AS timestamptz)", text(value.as_str().ok_or("it needs a time, written 2026-07-01T12:00:00Z")?)), Kind::Timestamp),
            "money" => {
                let bad = "it needs an amount and a currency, written {\"amount\": 200, \"currency\": \"USD\"}";
                let Some(Value::Number(amount)) = value.get("amount") else { return Err(bad.to_string()) };
                let currency = value.get("currency").and_then(Value::as_str).filter(|c| c.len() == 3 && c.chars().all(|x| x.is_ascii_alphabetic())).ok_or(bad)?;
                V::Money { amount: format!("({amount})"), currency: text(&currency.to_uppercase()) }
            }
            record if self.is_object_type(record) => {
                let object = value.as_str().ok_or("it needs a record, written Type/id")?;
                let id = object.strip_prefix(record).and_then(|rest| rest.strip_prefix('/')).filter(|id| !id.is_empty()).ok_or_else(|| format!("it needs a {record}, written {record}/id"))?;
                V::Rec { ty: record.to_string(), id: text(id), alias: None }
            }
            other => return Err(format!("{other} values can't be given yet")),
        })
    }

    /// Checks what an actor gave against what the action declares, and returns just the values it declares.
    pub fn check_params(&self, action: &Action, given: Option<&Value>) -> Result<Value, Problem> {
        let empty = Map::new();
        let given = match given {
            None | Some(Value::Null) => &empty,
            Some(Value::Object(map)) => map,
            Some(_) => return Err(Problem::refused("bad_param", "`params` has to be an object.", "Give each parameter by name.")),
        };
        if let Some(unknown) = given.keys().find(|name| !action.params.contains_key(*name)) {
            let names: Vec<&str> = action.params.keys().map(String::as_str).collect();
            return Err(Problem::refused("unknown_param", format!("This action has no parameter `{unknown}`."), format!("Its parameters are: {}.", names.join(", "))));
        }
        let mut out = Map::new();
        for (name, p) in &action.params {
            match given.get(name).filter(|v| !v.is_null()) {
                None if p.required => {
                    return Err(Problem::refused("missing_param", format!("`{name}` is required: {}", p.meaning), format!("Give `{name}`.")));
                }
                None => {}
                Some(value) => {
                    self.param_literal(name, p, value)?;
                    out.insert(name.clone(), value.clone());
                }
            }
        }
        Ok(Value::Object(out))
    }

    fn param_literal(&self, name: &str, p: &Param, value: &Value) -> Result<V, Problem> {
        if p.ty == "enum" && !value.as_str().is_some_and(|s| p.values.iter().any(|v| v == s)) {
            return Err(Problem::refused("bad_param", format!("`{name}` has to be one of: {}.", p.values.join(", ")), "Use one of those."));
        }
        self.literal(&p.ty, value).map_err(|why| Problem::refused("bad_param", format!("`{name}` is wrong: {why}."), "Fix the value."))
    }

    /// Checked parameters, ready for expressions to read as `params.x`.
    pub fn bind(&self, action: &Action, params: &Value) -> Result<Values, Problem> {
        let mut bound = HashMap::new();
        if let Value::Object(map) = params {
            for (name, value) in map {
                if let Some(p) = action.params.get(name) {
                    bound.insert(name.clone(), self.param_literal(name, p, value)?);
                }
            }
        }
        Ok(Values::from([("params".to_string(), bound)]))
    }

    fn translator(&self, record: Option<V>, values: &Values) -> Translator<'_> {
        Translator::new(&self.compiled.ontology, Mode::Full, record, &self.next).with_values(values.clone())
    }

    /// Works an expression out on the target.
    fn on_target(&self, target: &Target<'_>, expression: &str) -> Result<V, Problem> {
        let record = target.id.map(|_| root(target.ty));
        self.translator(record, &target.values).translate(expression).map_err(Problem::cant_translate)
    }

    /// The end of a query that's about the target: its record if it has one.
    fn selecting(&self, ty: &str, id: Option<&str>) -> String {
        match id {
            Some(id) => format!(" FROM {} r WHERE r._id = {}", table(ty), text(id)),
            None => String::new(),
        }
    }

    pub fn allowed<C: GenericClient>(&self, client: &mut C, target: &Target<'_>) -> Result<bool, Problem> {
        let Some(condition) = &target.action.allowed_if else { return Ok(true) };
        self.holds(client, target, condition)
    }

    /// Whether a condition holds on the target, worked out on the full data. A `null` doesn't hold.
    pub fn holds<C: GenericClient>(&self, client: &mut C, target: &Target<'_>, condition: &str) -> Result<bool, Problem> {
        let value = self.on_target(target, condition)?;
        let sql = format!("SELECT COALESCE({}, FALSE){}", bool_sql(&value).map_err(Problem::cant_translate)?, self.selecting(target.ty, target.id));
        Ok(client.query_typed_opt(&sql, &[])?.is_some_and(|row| row.get(0)))
    }

    /// Stops data moving somewhere less protected at runtime: the compiler knows a type's usual levels, but
    /// a record whose `raise` has fired is above them, even if the field is released.
    fn check_raised<C: GenericClient>(&self, client: &mut C, target: &Target<'_>, expressions: &[&str], ceiling: usize, whole_record: bool) -> Result<(), Problem> {
        let refused = || {
            Problem::refused(
                "raised_record",
                "This can't run on this record, because something it uses has been raised above where the value would go.",
                "A person who can see it should deal with this directly.",
            )
        };
        let Some(id) = target.id else { return Ok(()) };
        if whole_record {
            let usual = self.checker.read_need(target.ty).level;
            let row = client.query_typed_opt(&format!("SELECT r._level > {}{}", ceiling.max(usual), self.selecting(target.ty, Some(id))), &[])?;
            if row.is_some_and(|r| r.get(0)) {
                // A thread held for its mailbox's readers is one past the top level for everyone, and only they can act
                // on it, so its own level, without the hold, is what goes out: a person answers their own mail.
                let held = client.query_one("SELECT EXISTS (SELECT 1 FROM sepia.level_floors WHERE object_type = $1 AND object_id = $2 AND held)", &[&target.ty, &id])?.get::<_, bool>(0);
                let open = if held { sepia_schema::open_level(client, &self.compiled.ontology, target.ty, id).ok().flatten() } else { None };
                if !open.is_some_and(|level| level <= ceiling.max(usual) as i32) {
                    return Err(refused());
                }
            }
        }
        for expression in expressions {
            let reached = raised_sql(&self.compiled.ontology, ceiling, &target.values, root(target.ty), expression, &self.next).map_err(Problem::cant_translate)?;
            if let Some(condition) = reached {
                let row = client.query_typed_opt(&format!("SELECT COALESCE({condition}, TRUE){}", self.selecting(target.ty, Some(id))), &[])?;
                if row.is_some_and(|r| r.get(0)) {
                    return Err(refused());
                }
            }
        }
        Ok(())
    }

    /// Everything the checks can say before an action goes ahead, again before it's sent.
    pub fn check_call<C: GenericClient>(&self, client: &mut C, target: &Target<'_>) -> Result<(), Problem> {
        for effect in &target.action.effects {
            if let Effect::Call { system, with, .. } = effect {
                let expressions: Vec<&str> = with.values().map(String::as_str).collect();
                self.check_raised(client, target, &expressions, self.system_level(system), true)?;
            }
        }
        Ok(())
    }

    fn system_level(&self, system: &str) -> usize {
        let ont = &self.compiled.ontology;
        self.compiled.profiles.get(system).and_then(|p| ont.levels.iter().position(|l| *l == p.level)).unwrap_or(0)
    }

    /// Whether a rule or function reads any of these, directly or through what it uses.
    fn reads_any(&self, key: &str, changed: &BTreeSet<(String, String)>, seen: &mut BTreeSet<String>) -> bool {
        if !seen.insert(key.to_string()) {
            return false;
        }
        let reads = self.checker.reads.borrow().get(key).cloned().unwrap_or_default();
        reads.iter().any(|read| match read {
            Read::Member { ty, name } => changed.contains(&(ty.clone(), name.clone())) || self.reads_any(&format!("{ty}.{name}"), changed, seen),
            _ => false,
        })
    }

    /// Whether a rule only reads its own record's properties, directly or through functions.
    fn stays_on_record(&self, ty: &str, key: &str, seen: &mut BTreeSet<String>) -> bool {
        if !seen.insert(key.to_string()) {
            return true;
        }
        let reads = self.checker.reads.borrow().get(key).cloned().unwrap_or_default();
        reads.iter().all(|read| match read {
            Read::Member { ty: owner, name } => {
                owner == ty
                    && match self.checker.member(owner, name) {
                        Mem::One(_) | Mem::Many(_) => false,
                        Mem::Function(..) => self.stays_on_record(ty, &format!("{owner}.{name}"), seen),
                        _ => true,
                    }
            }
            _ => true,
        })
    }

    /// The other name of a link, on the record at its far end.
    fn far_side(&self, ty: &str, link: &str) -> Option<(String, String)> {
        let translator = Translator::new(&self.compiled.ontology, Mode::Full, None, &self.next);
        let (l, declared, forward) = translator.link_of(ty, link)?;
        Some((l.to.clone(), if forward { l.inverse } else { declared }))
    }

    fn for_each_owner(&self, ty: &str, path: &str, action: &Action) -> Option<String> {
        let scope = Scope { ty: Some(ty), params: Some(&action.params), ..Default::default() };
        let checked = self.checker.expression(path, scope, "for_each");
        *self.checker.diags.borrow_mut() = Default::default();
        match checked?.0 {
            Ty::List(inner) => match *inner {
                Ty::Rec(owner) => Some(owner),
                _ => None,
            },
            _ => None,
        }
    }

    /// What these effects change, so only the rules and levels that depend on them get checked.
    fn changed_by(&self, target: &Target<'_>, effects: &[Effect]) -> Changed {
        self.changes_of(target.ty, target.action, effects)
    }

    /// What an action on a type can write, whatever its values: each type and property or link it sets, links or
    /// unlinks, the far side of each link included, and each type it creates records of. A call's `on_done` counts.
    pub fn writes(&self, ty: &str, action: &Action) -> (BTreeSet<(String, String)>, BTreeSet<String>) {
        let mut changed = self.changes_of(ty, action, &action.effects);
        let after = self.changes_of(ty, action, &action.on_done);
        changed.members.extend(after.members);
        changed.created.extend(after.created);
        (changed.members, changed.created)
    }

    fn changes_of(&self, ty: &str, action: &Action, effects: &[Effect]) -> Changed {
        let mut changed = Changed::default();
        let link = |members: &mut BTreeSet<(String, String)>, owner: &str, name: &str| {
            members.insert((owner.to_string(), name.to_string()));
            if let Some(far) = self.far_side(owner, name) {
                members.insert(far);
            }
        };
        for effect in effects {
            match effect {
                Effect::Set(set) => changed.members.extend(set.keys().map(|p| (ty.to_string(), p.clone()))),
                Effect::Link(links) | Effect::Unlink(links) => {
                    changed.links = true;
                    links.keys().for_each(|name| link(&mut changed.members, ty, name));
                }
                Effect::Create { ty, set, link: links } => {
                    changed.created.insert(ty.clone());
                    changed.links |= !links.is_empty();
                    changed.members.extend(set.keys().map(|p| (ty.clone(), p.clone())));
                    links.keys().for_each(|name| link(&mut changed.members, ty, name));
                }
                Effect::ForEach { path, set } => {
                    if let Some(owner) = self.for_each_owner(ty, path, action) {
                        changed.members.extend(set.keys().map(|p| (owner.clone(), p.clone())));
                    }
                    changed.many = true;
                }
                // A record deleted takes its values and its links with it, wherever they're read from.
                Effect::Delete(what) => {
                    if let Some(gone) = self.deleted_type(ty, action, what) {
                        changed.created.insert(gone.clone());
                        changed.links = true;
                        changed.many = true;
                        if let Ok(t) = self.object_type(&gone) {
                            changed.members.extend(t.properties.keys().map(|p| (gone.clone(), p.clone())));
                            t.links.keys().for_each(|name| link(&mut changed.members, &gone, name));
                        }
                    }
                }
                Effect::Call { .. } => {}
            }
        }
        changed
    }

    /// The records breaking each invariant these effects could affect, before they apply.
    fn breaking_now<C: GenericClient>(&self, client: &mut C, target: &Target<'_>, changed: &Changed) -> Result<Vec<Breaking>, Problem> {
        let local = target.id.filter(|_| changed.created.is_empty() && !changed.links && !changed.many);
        let mut out = Vec::new();
        for (ty, rule, mut sql, stays) in self.invariants(changed)? {
            if let Some(id) = local.filter(|_| ty == target.ty && stays) {
                sql.push_str(&format!(" AND r._id = {}", text(id)));
            }
            let ids = ids_of(client, &sql)?;
            out.push(Breaking { ty, rule, sql, ids });
        }
        Ok(out)
    }

    /// Each invariant these changes could break: its type and name, what finds the records breaking it, and whether it
    /// reads nothing but its own record.
    fn invariants(&self, changed: &Changed) -> Result<Vec<(String, String, String, bool)>, Problem> {
        let mut out = Vec::new();
        for (ty, t) in &self.compiled.ontology.object_types {
            for (name, rule) in &t.rules {
                let Some(must) = rule.must.as_deref() else { continue };
                let key = format!("{ty}.{name}");
                if !changed.created.contains(ty) && !self.reads_any(&key, &changed.members, &mut BTreeSet::new()) {
                    continue;
                }
                let value = self.translator(Some(root(ty)), &Values::new()).translate(must).map_err(Problem::cant_translate)?;
                // An invariant only fails when it's false, the same as a database check.
                let sql = format!("SELECT r._id FROM {} r WHERE NOT COALESCE({}, TRUE)", table(ty), bool_sql(&value).map_err(Problem::cant_translate)?);
                out.push((ty.clone(), name.clone(), sql, self.stays_on_record(ty, &key, &mut BTreeSet::new())));
            }
        }
        Ok(out)
    }

    /// Applies effects, and undoes it all with a refusal if that breaks a rule.
    pub fn apply<C: GenericClient>(&self, client: &mut C, target: &Target<'_>, effects: &[Effect], run: i64) -> Result<Vec<Value>, Problem> {
        let changed = self.changed_by(target, effects);
        let before = self.breaking_now(client, target, &changed)?;
        // Where a level could change, what was written from here on is looked through for one that did.
        let mark = match self.levels_could_change(&changed) {
            true => Some(sepia_search::index::history_mark(client).map_err(|_| Problem::index_behind())?),
            false => None,
        };
        let mut changes = Vec::new();
        for (i, effect) in effects.iter().enumerate() {
            self.effect(client, target, effect, run, i, &mut changes)?;
        }
        if let Some(mark) = mark {
            let ont = &self.compiled.ontology;
            let mut written = changed_since(client, ont, mark)?;
            // One made with nothing in it has no line of its own.
            written.extend(changes.iter().filter_map(|c| c["object"].as_str()?.split_once('/')).map(|(ty, id)| (ty.to_string(), id.to_string())));
            apply_levels_to(client, ont, &written).map_err(|e| Problem::cant_translate(e.to_string()))?;
        }
        for was in before {
            let now = ids_of(client, &was.sql)?;
            if now.difference(&was.ids).next().is_some() {
                return Err(Problem::Refused {
                    code: "breaks_a_rule".to_string(),
                    message: "This would break one of the model's rules, so nothing changed.".to_string(),
                    fix: "Change what you're doing so the rule still holds. Nobody's request can override it.".to_string(),
                    rule: Some((was.ty, was.rule)),
                });
            }
        }
        if let Some(id) = target.id {
            flags::refresh(client, self.compiled, self.checker, Some((target.ty, id)))?;
        }
        // A record this made is checked against its rules now too, so its signals don't wait for the next sync.
        let created = changes.iter().filter(|c| c["created"] == true).filter_map(|c| c["object"].as_str()?.split_once('/')).map(|(ty, id)| (ty.to_string(), id.to_string()));
        match self.later {
            Some(later) => {
                let made = &mut later.borrow_mut().made;
                for object in created {
                    let level = made.remove(&object).flatten().filter(|_| mark.is_none());
                    made.insert(object, level);
                }
            }
            None => flags::refresh_records(client, self.compiled, self.checker, created)?,
        }
        // A record this raised or lowered, and what links to it, is found in search at its new level from now on.
        if let Some(mark) = mark {
            sepia_search::index::refresh_since(client, self.compiled, self.checker, mark).map_err(|_| Problem::index_behind())?;
        }
        Ok(changes)
    }

    /// Whether a change could alter any record's level.
    fn levels_could_change(&self, changed: &Changed) -> bool {
        self.compiled.ontology.object_types.iter().any(|(ty, t)| {
            t.security.raise.iter().any(|raise| match raise {
                // Its condition only names properties of its own record, so a link to one can't change it.
                Raise::When { .. } => changed.created.contains(ty) || changed.members.iter().any(|(owner, name)| owner == ty && t.properties.contains_key(name)),
                Raise::From { link } => changed.created.contains(ty) || changed.members.contains(&(ty.clone(), link.clone())),
            })
        })
    }

    fn effect<C: GenericClient>(&self, client: &mut C, target: &Target<'_>, effect: &Effect, run: i64, index: usize, changes: &mut Vec<Value>) -> Result<(), Problem> {
        let no_record = || Problem::cant_translate("this effect needs a record".to_string());
        match effect {
            Effect::Set(set) => {
                let id = target.id.ok_or_else(no_record)?;
                self.set_values(client, target, target.ty, &[id.to_string()], set, run, changes)
            }
            Effect::Link(links) => {
                let id = target.id.ok_or_else(no_record)?;
                for (name, value) in links {
                    self.link(client, target, target.ty, id, name, value, true, run, changes)?;
                }
                Ok(())
            }
            Effect::Unlink(links) => {
                let id = target.id.ok_or_else(no_record)?;
                for (name, value) in links {
                    self.link(client, target, target.ty, id, name, value, false, run, changes)?;
                }
                Ok(())
            }
            Effect::Create { ty, set, link } => self.create(client, target, ty, set, link, run, index, changes),
            Effect::ForEach { path, set } => {
                let owner = self.for_each_owner(target.ty, path, target.action).ok_or_else(|| Problem::cant_translate(format!("`{path}` isn't a list of records")))?;
                let V::List(list) = self.on_target(target, path)? else { return Ok(()) };
                let item = single_column(&list.item).map_err(Problem::cant_translate)?;
                let wheres = if list.wheres.is_empty() { "TRUE".to_string() } else { list.wheres.join(" AND ") };
                let sql = match target.id {
                    Some(id) => format!(
                        "SELECT DISTINCT i.v FROM {} r CROSS JOIN LATERAL (SELECT {item} AS v FROM {} WHERE {wheres}) i WHERE r._id = {}",
                        table(target.ty),
                        list.from,
                        text(id),
                    ),
                    None => format!("SELECT DISTINCT {item} FROM {} WHERE {wheres}", list.from),
                };
                let ids: Vec<String> = client.query_typed(&sql, &[])?.iter().filter_map(|r| r.get(0)).collect();
                if ids.is_empty() {
                    return Ok(());
                }
                self.set_values(client, target, &owner, &ids, set, run, changes)
            }
            Effect::Call { .. } => Ok(()),
            Effect::Delete(what) => {
                let value = self.on_target(target, what)?;
                let V::Rec { ty, .. } = &value else { return Err(Problem::cant_translate(format!("`delete: {what}` doesn't give one record"))) };
                let sql = format!("SELECT ({})::text{}", single_column(&value).map_err(Problem::cant_translate)?, self.selecting(target.ty, target.id));
                let id: Option<String> = client.query_typed_opt(&sql, &[])?.and_then(|r| r.get(0));
                match id {
                    Some(id) => self.delete(client, ty, &id, run, changes),
                    // Nothing given, such as an empty link: there's nothing to delete.
                    None => Ok(()),
                }
            }
        }
    }

    /// The type of the record a `delete` gives: the target's for `this`, or a parameter's.
    fn deleted_type(&self, ty: &str, action: &Action, what: &str) -> Option<String> {
        let what = what.trim();
        if what == "this" {
            return Some(ty.to_string());
        }
        let param = what.strip_prefix("params.")?;
        action.params.get(param).map(|p| p.ty.clone()).filter(|t| self.is_object_type(t))
    }

    /// Deletes one record (language 0.2): it no longer comes back from a read, and its history keeps it as it was, with
    /// the run that deleted it, so who did it and when is on the record. Its links go with it. A finalized record, or a
    /// part frozen with one, is never deleted.
    fn delete<C: GenericClient>(&self, client: &mut C, ty: &str, id: &str, run: i64, changes: &mut Vec<Value>) -> Result<(), Problem> {
        let frozen = client.query_opt("SELECT 1 FROM sepia.frozen_records WHERE object_type = $1 AND object_id = $2", &[&ty, &id])?;
        if frozen.is_some() {
            return Err(Problem::refused(
                "frozen",
                "This would delete a record that was finalized, so nothing changed.",
                "A finalized record and its parts stay as they were frozen. Correct it with an action its app allows on it, such as a credit note.",
            ));
        }
        let t = self.object_type(ty)?;
        let shown: Vec<String> = t.properties.iter().map(|(name, p)| format!("{}, {}", text(name), property_json(name, p))).collect();
        let shown = if shown.is_empty() { "'{}'::jsonb".to_string() } else { format!("jsonb_build_object({})", shown.join(", ")) };
        let Some(row) = client.query_opt(&format!("SELECT {shown} FROM {} r WHERE r._id = $1 FOR UPDATE", table(ty)), &[&id])? else {
            return Ok(());
        };
        let values: Value = row.get(0);
        for (name, value) in values.as_object().into_iter().flatten() {
            if !value.is_null() {
                writes_history(client, ty, id, name, value, &Value::Null, run)?;
            }
        }
        let links = client.query(
            "DELETE FROM sepia.links WHERE (from_type = $1 AND from_id = $2) OR (to_type = $1 AND to_id = $2) RETURNING from_type, link, from_id, to_id",
            &[&ty, &id],
        )?;
        let mut linked = Vec::new();
        for row in &links {
            let (from_type, link, from_id, to_id): (String, String, String, String) = (row.get(0), row.get(1), row.get(2), row.get(3));
            writes_history(client, &from_type, &from_id, &format!("link:{link}"), &json!(to_id), &Value::Null, run)?;
            linked.push((from_type, from_id));
        }
        client.execute(&format!("DELETE FROM {} WHERE _id = $1", table(ty)), &[&id])?;
        writes_history(client, ty, id, DELETED, &Value::Null, &json!(true), run)?;
        // It's found in search no more, and what linked to it is found without it.
        let mut refreshed: Vec<(String, String)> = vec![(ty.to_string(), id.to_string())];
        refreshed.extend(linked.into_iter().filter(|(t, i)| !(t == ty && i == id)));
        sepia_search::index::refresh_records(client, self.compiled, self.checker, &refreshed).map_err(|_| Problem::index_behind())?;
        changes.push(json!({ "object": format!("{ty}/{id}"), "deleted": true }));
        Ok(())
    }

    fn value_for(&self, translator: &Translator<'_>, p: &Property, expression: &str) -> Result<V, Problem> {
        if is_enum_name(p, expression) {
            return Ok(scalar(text(expression.trim()), Kind::Text));
        }
        translator.translate(expression).map_err(Problem::cant_translate)
    }

    #[allow(clippy::too_many_arguments)]
    fn set_values<C: GenericClient>(&self, client: &mut C, target: &Target<'_>, owner: &str, ids: &[String], set: &IndexMap<String, String>, run: i64, changes: &mut Vec<Value>) -> Result<(), Problem> {
        let t = self.object_type(owner)?;
        let (target_table, translator) = (table(owner), self.translator(Some(root(owner)), &target.values));
        let (mut assigned, mut shown) = (Vec::new(), Vec::new());
        for (name, expression) in set {
            let p = t.properties.get(name).ok_or_else(|| Problem::cant_translate(format!("{owner} has no property `{name}`")))?;
            // A value read from elsewhere can't land somewhere less protected than where it's from.
            let need = self.checker.member_need(owner, name).level;
            let follows_a_link = !is_enum_name(p, expression)
                && raised_sql(&self.compiled.ontology, need, &target.values, root(owner), expression, &self.next).map_err(Problem::cant_translate)?.is_some();
            if follows_a_link {
                for id in ids {
                    let levels = client.query_opt(&format!("SELECT r._level FROM {target_table} r WHERE r._id = $1"), &[id])?;
                    let level = levels.map(|r| r.get::<_, i32>(0) as usize).unwrap_or(0);
                    let on_record = Target { ty: owner, id: Some(id), name: target.name, action: target.action, values: target.values.clone() };
                    self.check_raised(client, &on_record, &[expression], need.max(level), false)?;
                }
            }
            let value = self.value_for(&translator, p, expression)?;
            assigned.extend(assignments(name, p, &value)?);
            shown.push(format!("{}, {}", text(name), property_json(name, p)));
        }
        let shown = format!("jsonb_build_object({})", shown.join(", "));
        let old = client.query(&format!("SELECT r._id, {shown} FROM {target_table} r WHERE r._id = ANY($1) FOR UPDATE"), &[&ids])?;
        // A finalized record changes only through an action on it that its app names as a correction, which the engine
        // checks before it runs. Nothing reaches one from another record.
        let frozen = client.query(
            "SELECT 1 FROM sepia.frozen_records WHERE object_type = $1 AND object_id = ANY($2) AND NOT (object_type = $3 AND object_id = $4 AND part_of_id IS NULL) LIMIT 1",
            &[&owner, &ids, &target.ty, &target.id.unwrap_or_default()],
        )?;
        if !frozen.is_empty() {
            return Err(Problem::refused(
                "frozen",
                "This would change a record that was finalized, so nothing changed.",
                "A finalized record stays as it was frozen. Correct it with an action its app allows on it, such as a credit note.",
            ));
        }
        let assigned: Vec<String> = assigned.into_iter().map(|(column, value)| format!("{column} = {value}")).collect();
        let new = client.query(&format!("UPDATE {target_table} r SET {} WHERE r._id = ANY($1) RETURNING r._id, {shown}", assigned.join(", ")), &[&ids])?;
        if new.len() != ids.len() {
            return Err(Problem::refused("record_gone", "A record this changes isn't there any more, so nothing changed.", "Check where it went."));
        }
        for row in &new {
            let (id, values): (String, Value) = (row.get(0), row.get(1));
            let before: Value = old.iter().find(|o| o.get::<_, String>(0) == id).map(|o| o.get(1)).unwrap_or(Value::Null);
            for name in set.keys() {
                let (from, to) = (&before[name], &values[name]);
                if to.is_null() && t.properties[name].required {
                    return Err(Problem::refused("clears_required", format!("This would leave `{name}` empty, and it's required."), "Give it a value."));
                }
                if from != to {
                    writes_history(client, owner, &id, name, from, to, run)?;
                    changes.push(json!({ "object": format!("{owner}/{id}"), "property": name }));
                }
            }
        }
        Ok(())
    }

    /// Adds or removes one link. The far end's id is worked out from the target, and it has to exist.
    #[allow(clippy::too_many_arguments)]
    fn link<C: GenericClient>(&self, client: &mut C, target: &Target<'_>, owner: &str, owner_id: &str, name: &str, expression: &str, adding: bool, run: i64, changes: &mut Vec<Value>) -> Result<(), Problem> {
        let translator = Translator::new(&self.compiled.ontology, Mode::Full, None, &self.next);
        let (l, declared, forward) = translator.link_of(owner, name).ok_or_else(|| Problem::cant_translate(format!("{owner} has no link `{name}`")))?;
        let value = self.on_target(target, expression)?;
        let sql = format!("SELECT ({})::text{}", single_column(&value).map_err(Problem::cant_translate)?, self.selecting(target.ty, target.id));
        let far: Option<String> = client.query_typed_opt(&sql, &[])?.and_then(|r| r.get(0));
        let Some(far) = far else {
            // An input that may be left out was, such as a supplier nobody knows yet: there's no link to make.
            let left_out = expression.trim().strip_prefix("params.").and_then(|p| target.action.params.get(p)).is_some_and(|p| !p.required);
            if adding && !left_out {
                return Err(Problem::refused("link_target_missing", format!("There's nothing to link `{name}` to."), "Give a record that exists."));
            }
            return Ok(());
        };
        if adding && client.query_typed_opt(&format!("SELECT 1 FROM {} WHERE _id = $1", table(&l.to)), &[(&far, Type::TEXT)])?.is_none() {
            return Err(Problem::refused("link_target_missing", format!("There's nothing to link `{name}` to."), "Give a record that exists."));
        }
        let (from_type, from_id, to_type, to_id) = if forward { (owner, owner_id, l.to.as_str(), far.as_str()) } else { (l.to.as_str(), far.as_str(), owner, owner_id) };
        let property = format!("link:{declared}");
        let object = format!("{owner}/{owner_id}");
        if !adding {
            let gone = client.execute("DELETE FROM sepia.links WHERE from_type = $1 AND link = $2 AND from_id = $3 AND to_id = $4", &[&from_type, &declared, &from_id, &to_id])?;
            if gone > 0 {
                writes_history(client, from_type, from_id, &property, &json!(to_id), &Value::Null, run)?;
                changes.push(json!({ "object": object, "link": name }));
            }
            return Ok(());
        }
        // A side that holds one record gets this one in place of what it had, whichever side this was added from.
        let as_declared = self.object_type(from_type)?.links.get(&declared).cloned().unwrap_or_default();
        for (column, near, holds) in [("from_id", from_id, &as_declared.cardinality), ("to_id", to_id, &as_declared.inverse_cardinality)] {
            if holds != "one" {
                continue;
            }
            let old = client.query(&format!("DELETE FROM sepia.links WHERE from_type = $1 AND link = $2 AND {column} = $3 AND NOT (from_id = $4 AND to_id = $5) RETURNING from_id, to_id"), &[&from_type, &declared, &near, &from_id, &to_id])?;
            for row in &old {
                let (was_from, was_to): (String, String) = (row.get(0), row.get(1));
                writes_history(client, from_type, &was_from, &property, &json!(was_to), &Value::Null, run)?;
            }
        }
        let added = client.execute_typed(
            "INSERT INTO sepia.links (from_type, link, from_id, to_type, to_id) VALUES ($1, $2, $3, $4, $5) ON CONFLICT DO NOTHING",
            &[(&from_type, Type::TEXT), (&declared, Type::TEXT), (&from_id, Type::TEXT), (&to_type, Type::TEXT), (&to_id, Type::TEXT)],
        )?;
        if added > 0 {
            writes_history(client, from_type, from_id, &property, &Value::Null, &json!(to_id), run)?;
            changes.push(json!({ "object": object, "link": name }));
        }
        Ok(())
    }

    /// The columns a record's values go in as it's made, and what each is set to, as SQL.
    fn set_in(&self, translator: &Translator<'_>, ty: &str, set: &IndexMap<String, String>) -> Result<(Vec<String>, Vec<String>), Problem> {
        let t = self.object_type(ty)?;
        let mut out = (Vec::new(), Vec::new());
        for (name, expression) in set {
            let p = t.properties.get(name).ok_or_else(|| Problem::cant_translate(format!("{ty} has no property `{name}`")))?;
            let value = self.value_for(translator, p, expression)?;
            for (column, sql) in assignments(name, p, &value)? {
                out.0.push(column);
                out.1.push(sql);
            }
        }
        Ok(out)
    }

    /// Whether running this action only makes one record out of what it's given. Nothing in the store decides whether it
    /// may, nothing else changes, and no record's level could. What such a run does is known before it's written, so
    /// many of them can be written together.
    pub fn only_makes(&self, ty: &str, action: &Action) -> bool {
        let [Effect::Create { ty: made, set, link: links }] = action.effects.as_slice() else { return false };
        let Ok(t) = self.object_type(made) else { return false };
        if action.target != "none" || action.allowed_if.is_some() || matches!(action.undo, Undo::Action { .. }) || self.levels_could_change(&self.changes_of(ty, action, &action.effects)) {
            return false;
        }
        let from_what_its_given = |(name, expression): (&String, &String)| {
            if t.properties.get(name).is_some_and(|p| is_enum_name(p, expression)) {
                return true;
            }
            let checked = self.checker.expression(expression, Scope { params: Some(&action.params), ..Default::default() }, "import");
            *self.checker.diags.borrow_mut() = Default::default();
            checked.is_some_and(|(_, reads, ..)| reads.iter().all(|read| matches!(read, Read::Param { .. })))
        };
        let mut named = BTreeSet::new();
        let to_a_given_record = |(name, expression): (&String, &String)| {
            let given = given_record(expression).and_then(|p| action.params.get(p)).is_some_and(|p| self.is_object_type(&p.ty));
            let translator = Translator::new(&self.compiled.ontology, Mode::Full, None, &self.next);
            let Some((l, declared, forward)) = translator.link_of(made, name).filter(|_| given) else { return false };
            // A far side that holds one record would give up the one it has.
            let from = if forward { made.as_str() } else { l.to.as_str() };
            let as_declared = self.object_type(from).ok().and_then(|t| t.links.get(&declared));
            let far_holds = as_declared.map(|l| if forward { l.inverse_cardinality.as_str() } else { l.cardinality.as_str() });
            far_holds.is_some_and(|holds| holds != "one") && named.insert((from.to_string(), declared, forward))
        };
        set.iter().all(from_what_its_given) && links.iter().all(to_a_given_record)
    }

    /// Works out the record a run of an action that `only_makes` one will make, and leaves it to be written with the
    /// others ([`Self::write_new`]). It gives what the run changes, as [`Self::proceed`] does.
    pub fn make(&self, target: &Target<'_>, params: &Value, run: i64) -> Result<Vec<Value>, Problem> {
        let ([Effect::Create { ty, set, link: links }], Some(later)) = (target.action.effects.as_slice(), self.later) else {
            return Err(Problem::cant_translate("this doesn't only make a record".to_string()));
        };
        let id = made_id(run, 0);
        let object = format!("{ty}/{id}");
        let (_, values) = self.set_in(&self.translator(None, &target.values), ty, set)?;
        let (mut linked, mut changes) = (Vec::new(), Vec::new());
        for (name, expression) in links {
            // An input that may be left out was, so there's no link to make.
            let Some((_, far)) = given_record(expression).and_then(|p| params[p].as_str()).and_then(|far| far.split_once('/')) else { continue };
            linked.push((name.clone(), far.to_string()));
            changes.push(json!({ "object": object, "link": name }));
        }
        changes.push(json!({ "object": object, "created": true }));
        let mut later = later.borrow_mut();
        // `write_new` makes sure of the level.
        later.made.insert((ty.clone(), id.clone()), Some(self.checker.read_need(ty).level));
        later.new.push(New { id, values, links: linked });
        Ok(changes)
    }

    /// Writes the records left by many runs of one action, each with its history and its links. If any of them couldn't
    /// have been made alone, it fails for them all, without saying which it was.
    pub fn write_new<C: GenericClient>(&self, client: &mut C, on: &str, action: &Action) -> Result<(), Problem> {
        let new = self.later.map(|later| std::mem::take(&mut later.borrow_mut().new)).unwrap_or_default();
        let [Effect::Create { ty, set, link: links }] = action.effects.as_slice() else { return Ok(()) };
        if new.is_empty() {
            return Ok(());
        }
        let one_cant = || Problem::refused("not_together", "One of these can't be made.", "Make them one at a time.");
        let t = self.object_type(ty)?;
        let ids: Vec<&str> = new.iter().map(|n| n.id.as_str()).collect();
        // A rule that reads only its own record is asked about the new ones, and any other about every record.
        let mut before = Vec::new();
        let mut own = Vec::new();
        for (of, _, sql, stays) in self.invariants(&self.changes_of(on, action, &action.effects))? {
            if stays && of == *ty {
                own.push(format!("{sql} AND r._id = ANY($1) LIMIT 1"));
            } else {
                before.push((ids_of(client, &sql)?, sql));
            }
        }

        let last: i64 = client.query_typed_one("SELECT COALESCE(max(id), 0) FROM sepia.syncs", &[])?.get(0);
        // Its columns are the same whatever it's given, as here nothing.
        let (columns, _) = self.set_in(&self.translator(None, &Values::from([("params".to_string(), HashMap::new())])), ty, set)?;
        let columns: String = columns.iter().map(|c| format!(", {c}")).collect();
        let rows: Vec<String> = new.iter().map(|n| format!("({}, {last}, {last}{})", text(&n.id), n.values.iter().map(|v| format!(", {v}")).collect::<String>())).collect();
        let names = named_values(t, set);
        let said = match names.is_empty() {
            true => String::new(),
            false => format!(
                ", said AS (INSERT INTO sepia.history (object_type, object_id, property, old_value, new_value, source, run_id, at)
                 SELECT {}, r._id, x.p, NULL, x.v, 'action', {RUN_OF_ID}, now() FROM (SELECT *, _id AS made FROM r) r CROSS JOIN LATERAL (VALUES {}) AS x(p, v) WHERE x.v IS NOT NULL)",
                text(ty),
                names.join(", ")
            ),
        };
        let filled: String = set.keys().filter_map(|name| Some((name, t.properties.get(name)?))).filter(|(_, p)| p.required).map(|(name, p)| format!(" AND {} IS NOT NULL", property_json(name, p))).collect();
        let sql = format!(
            "WITH r AS (INSERT INTO {} (_id, _first_sync, _last_change{columns}) VALUES {} RETURNING *){said} SELECT count(*) FROM r WHERE r._level = {}{filled}",
            table(ty),
            rows.join(", "),
            self.checker.read_need(ty).level
        );
        if client.query_typed_one(&sql, &[])?.get::<_, i64>(0) != new.len() as i64 {
            return Err(one_cant());
        }

        let translator = Translator::new(&self.compiled.ontology, Mode::Full, None, &self.next);
        for name in links.keys() {
            let (near, far): (Vec<&str>, Vec<&str>) = new.iter().flat_map(|n| n.links.iter().filter(|(l, _)| l == name).map(|(_, far)| (n.id.as_str(), far.as_str()))).unzip();
            if near.is_empty() {
                continue;
            }
            let (l, declared, forward) = translator.link_of(ty, name).ok_or_else(|| Problem::cant_translate(format!("{ty} has no link `{name}`")))?;
            let (from_type, from_id, to_type, to_id) = if forward { (ty, "made", &l.to, "far") } else { (&l.to, "far", ty, "made") };
            let added = client.query_typed_one(
                &format!(
                    "WITH v AS (SELECT v.* FROM unnest($1, $2) AS v(made, far) JOIN {} f ON f._id = v.far),
                     added AS (INSERT INTO sepia.links (from_type, link, from_id, to_type, to_id) SELECT {from}, {link}, {from_id}, {}, {to_id} FROM v),
                     said AS (INSERT INTO sepia.history (object_type, object_id, property, old_value, new_value, source, run_id, at)
                              SELECT {from}, {from_id}, 'link:' || {link}, NULL, to_jsonb({to_id}), 'action', {RUN_OF_ID}, now() FROM v)
                     SELECT count(*) FROM v",
                    table(&l.to),
                    text(to_type),
                    from = text(from_type),
                    link = text(&declared),
                ),
                &[(&near, Type::TEXT_ARRAY), (&far, Type::TEXT_ARRAY)],
            )?;
            if added.get::<_, i64>(0) != near.len() as i64 {
                return Err(one_cant());
            }
        }

        for sql in own {
            if !client.query_typed(&sql, &[(&ids, Type::TEXT_ARRAY)])?.is_empty() {
                return Err(one_cant());
            }
        }
        for (was, sql) in before {
            if ids_of(client, &sql)?.difference(&was).next().is_some() {
                return Err(one_cant());
            }
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn create<C: GenericClient>(&self, client: &mut C, target: &Target<'_>, ty: &str, set: &IndexMap<String, String>, links: &IndexMap<String, String>, run: i64, index: usize, changes: &mut Vec<Value>) -> Result<(), Problem> {
        let t = self.object_type(ty)?;
        let id = made_id(run, index);
        let translator = self.translator(target.id.map(|_| root(target.ty)), &target.values);
        let last = "(SELECT COALESCE(max(id), 0) FROM sepia.syncs)";
        let (set_columns, set_values) = self.set_in(&translator, ty, set)?;
        let mut columns = vec!["_id".to_string(), "_first_sync".to_string(), "_last_change".to_string()];
        columns.extend(set_columns);
        let mut values = vec![text(&id), last.to_string(), last.to_string()];
        values.extend(set_values);
        let names = named_values(t, set);
        // Each value it's made with goes in its history, in the same statement.
        let said = match names.is_empty() {
            true => "SELECT NULL::text AS p WHERE false".to_string(),
            false => format!(
                "INSERT INTO sepia.history (object_type, object_id, property, old_value, new_value, source, run_id, at)
                 SELECT {}, {}, x.p, NULL, x.v, 'action', {run}, now() FROM r CROSS JOIN LATERAL (VALUES {}) AS x(p, v) WHERE x.v IS NOT NULL RETURNING property AS p",
                text(ty),
                text(&id),
                names.join(", ")
            ),
        };
        let sql = format!(
            "WITH r AS (INSERT INTO {} ({}) SELECT {}{} RETURNING *), said AS ({said})
             SELECT (SELECT _level FROM r), ARRAY(SELECT p FROM said)",
            table(ty),
            columns.join(", "),
            values.join(", "),
            self.selecting(target.ty, target.id),
        );
        let row = client.query_typed_one(&sql, &[])?;
        let given: Vec<String> = row.get(1);
        let Some(mut level) = row.get::<_, Option<i32>>(0) else { return Err(Problem::cant_translate(format!("the {} it's made from isn't there any more", target.ty))) };
        if let Some(name) = set.keys().find(|name| t.properties[*name].required && !given.contains(name)) {
            return Err(Problem::refused("clears_required", format!("This would leave `{name}` empty, and it's required."), "Give it a value."));
        }
        for (name, expression) in links {
            self.link(client, target, ty, &id, name, expression, true, run, changes)?;
        }
        changes.push(json!({ "object": format!("{ty}/{id}"), "created": true }));
        // The new record's level follows from its links, so it's worked out before anything is moved into it.
        if !t.security.raise.is_empty() {
            apply_levels_to(client, &self.compiled.ontology, &BTreeSet::from([(ty.to_string(), id.clone())])).map_err(|e| Problem::cant_translate(e.to_string()))?;
            level = client.query_typed_one(&format!("SELECT _level FROM {} WHERE _id = $1", table(ty)), &[(&id, Type::TEXT)])?.get(0);
        }
        if let Some(later) = self.later {
            later.borrow_mut().made.insert((ty.to_string(), id.clone()), Some(level as usize));
        }
        let expressions: Vec<&str> = set.iter().filter(|(name, value)| !is_enum_name(&t.properties[*name], value)).map(|(_, value)| value.as_str()).collect();
        self.check_raised(client, target, &expressions, level as usize, true)
    }

    /// The values an undo will use, worked out before this action changes anything.
    fn undo_values<C: GenericClient>(&self, client: &mut C, target: &Target<'_>) -> Result<Option<Value>, Problem> {
        let Undo::Action { with, action } = &target.action.undo else { return Ok(None) };
        let undoing = self.action_of(target.ty, action);
        let mut out = Map::new();
        for (name, expression) in with {
            let bare = expression.trim();
            let is_enum = undoing.and_then(|a| a.params.get(name)).is_some_and(|p| p.ty == "enum" && p.values.iter().any(|v| v == bare));
            let value = if is_enum { scalar(text(bare), Kind::Text) } else { self.on_target(target, expression)? };
            let sql = format!("SELECT {}{}", json_sql(&value).map_err(Problem::cant_translate)?, self.selecting(target.ty, target.id));
            if let Some(found) = client.query_typed_opt(&sql, &[])?.and_then(|r| r.get::<_, Option<Value>>(0)) {
                out.insert(name.clone(), found);
            }
        }
        Ok(Some(Value::Object(out)))
    }

    /// Saves the outgoing call, with its values as they stand now, for the outbox worker.
    fn enqueue<C: GenericClient>(&self, client: &mut C, target: &Target<'_>, system: &str, operation: &str, with: &IndexMap<String, String>, run: i64) -> Result<(), Problem> {
        let declared = self.compiled.profiles.get(system).and_then(|p| p.operations.get(operation));
        let mut params = Map::new();
        for (name, expression) in with {
            let value = self.on_target(target, expression)?;
            let sql = format!("SELECT {}{}", json_sql(&value).map_err(Problem::cant_translate)?, self.selecting(target.ty, target.id));
            match client.query_typed_opt(&sql, &[])?.and_then(|r| r.get::<_, Option<Value>>(0)) {
                Some(found) => {
                    params.insert(name.clone(), found);
                }
                None if declared.and_then(|o| o.params.get(name)).is_some_and(|p| p.required) => {
                    return Err(Problem::refused("missing_value", format!("`{system}.{operation}` needs `{name}`, and this record has no value for it."), "Fill it in first."));
                }
                None => {}
            }
        }
        client.execute(
            "INSERT INTO sepia.outbox (run_id, system, operation, params, idempotency_key)
             VALUES ($1::bigint, $2, $3, $4, 'sepia-' || $1::bigint::text || '-' || md5(random()::text || clock_timestamp()::text))",
            &[&run, &system, &operation, &Value::Object(params)],
        )?;
        Ok(())
    }

    /// Takes a run that's cleared to go: it applies now if it's local, or goes in the outbox if it calls
    /// another system. Returns the state it ends up in and what it changed.
    pub fn proceed<C: GenericClient>(&self, client: &mut C, target: &Target<'_>, run: i64) -> Result<(String, Vec<Value>), Problem> {
        let undo = self.undo_values(client, target)?;
        let call = target.action.effects.iter().find_map(|e| match e {
            Effect::Call { system, operation, with } => Some((system, operation, with)),
            _ => None,
        });
        if let Some((system, operation, with)) = call {
            client.execute_typed("UPDATE sepia.runs SET undo_params = $2 WHERE id = $1", &[(&run, Type::INT8), (&undo, Type::JSONB)])?;
            self.check_call(client, target)?;
            self.enqueue(client, target, system, operation, with, run)?;
            client.execute("UPDATE sepia.runs SET state = 'pending' WHERE id = $1", &[&run])?;
            return Ok(("pending".to_string(), Vec::new()));
        }
        let changes = self.apply(client, target, &target.action.effects, run)?;
        if let Some(later) = self.later.filter(|_| undo.is_none()) {
            later.borrow_mut().done.push(run);
            return Ok(("done".to_string(), changes));
        }
        // What would undo it, and that it's done, are kept in one statement.
        client.execute_typed("UPDATE sepia.runs SET undo_params = $2, state = 'done', finished_at = now() WHERE id = $1", &[(&run, Type::INT8), (&undo, Type::JSONB)])?;
        Ok(("done".to_string(), changes))
    }

    /// Works out whether a run with no call would work, without keeping anything, so a person isn't asked to
    /// approve something that can't happen.
    pub fn try_out<C: GenericClient>(&self, client: &mut C, target: &Target<'_>, run: i64) -> Result<(), Problem> {
        let local = !target.action.effects.iter().any(|e| matches!(e, Effect::Call { .. }));
        if !local {
            return self.check_call(client, target);
        }
        client.batch_execute("SAVEPOINT trying")?;
        let result = self.apply(client, target, &target.action.effects, run);
        client.batch_execute("ROLLBACK TO SAVEPOINT trying; RELEASE SAVEPOINT trying")?;
        result.map(|_| ())
    }

    /// What this action's call declares it returns.
    fn returns_of(&self, action: &'a Action) -> Option<&'a IndexMap<String, String>> {
        let compiled = self.compiled;
        action.effects.iter().find_map(|e| match e {
            Effect::Call { system, operation, .. } => compiled.profiles.get(system).and_then(|p| p.operations.get(operation)).map(|o| &o.returns),
            _ => None,
        })
    }

    /// Just the parts of what came back that the profile declares.
    pub fn declared_result(&self, run: &Run, result: &Value) -> Value {
        let declared = self.action_of(&run.ty, &run.action).and_then(|a| self.returns_of(a));
        let kept: Map<String, Value> = declared.into_iter().flatten().filter_map(|(name, _)| result.get(name).filter(|v| !v.is_null()).map(|v| (name.clone(), v.clone()))).collect();
        Value::Object(kept)
    }

    /// What `on_done` reads from the result that this result doesn't hold. A person saying a call happened has
    /// to say what it returned, or a value that came back would be cleared.
    pub fn missing_from_result(&self, run: &Run, result: &Value) -> Vec<String> {
        let Some(action) = self.action_of(&run.ty, &run.action) else { return Vec::new() };
        let mut used = String::new();
        for effect in &action.on_done {
            if let Effect::Set(set) = effect {
                used.extend(set.values().map(|v| format!("{v} ")));
            }
        }
        self.returns_of(action).into_iter().flatten().filter(|(name, _)| used.contains(&format!("result.{name}")) && result.get(*name).is_none_or(Value::is_null)).map(|(name, _)| name.clone()).collect()
    }

    /// A call came back done, or a person says it did: the local changes apply, with `result` as it returned.
    pub fn finish_done<C: GenericClient>(&self, client: &mut C, run: &Run, result: &Value) -> Result<(), Problem> {
        let action = self.action_of(&run.ty, &run.action).ok_or_else(|| Problem::refused("unknown_action", "The model no longer has this action.", "Settle it as done_without_changes or not_done."))?;
        let mut values = self.bind(action, &run.params)?;
        let returns = self.returns_of(action);
        let mut returned = HashMap::new();
        let mut kept = Map::new();
        for (name, ty) in returns.into_iter().flatten() {
            if let Some(value) = result.get(name).filter(|v| !v.is_null()) {
                let literal = self.literal(ty, value).map_err(|why| Problem::refused("bad_result", format!("`{name}` came back wrong: {why}."), "Check the connector."))?;
                returned.insert(name.clone(), literal);
                kept.insert(name.clone(), value.clone());
            }
        }
        values.insert("result".to_string(), returned);
        let target = Target { ty: &run.ty, id: run.object_id.as_deref(), name: &run.action, action, values };
        self.apply(client, &target, &action.on_done, run.id)?;
        client.execute("UPDATE sepia.runs SET state = 'done', result = $2, finished_at = now() WHERE id = $1", &[&run.id, &Value::Object(kept)])?;
        Ok(())
    }

    /// The other system refused, or the call never left: nothing changes, and someone hears about it.
    pub fn finish_rejected<C: GenericClient>(&self, client: &mut C, run: &Run, message: &str) -> Result<(), Problem> {
        client.execute("UPDATE sepia.runs SET state = 'rejected', message = $2, finished_at = now() WHERE id = $1", &[&run.id, &message])?;
        flags::raise_rejected(client, self.checker, run, message)?;
        Ok(())
    }
}

#[derive(Default)]
struct Changed {
    members: BTreeSet<(String, String)>,
    created: BTreeSet<String>,
    links: bool,
    many: bool,
}

struct Breaking {
    ty: String,
    rule: String,
    sql: String,
    ids: BTreeSet<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use sepia_ontology::{Inputs, compile_full};

    fn compiled_model() -> Compiled {
        let yaml = r#"
language: "0.1"
levels: [public, internal, confidential]
object_types:
  Task:
    meaning: "A work item."
    title: title
    properties:
      title: { type: string, required: true, meaning: "Title." }
      done: { type: boolean, meaning: "Finished." }
    security:
      read: { level: internal }
      actions:
        create_task: { run: { level: internal }, eyes: 0 }
        mark_done: { run: { level: internal }, eyes: 0 }
    actions:
      create_task:
        target: none
        meaning: "Create a task."
        use_when: "A new task is needed."
        context: []
        undo: irreversible
        params:
          title: { type: string, required: true, meaning: "Title." }
        effects:
          - create: Task
            set:
              title: params.title
              done: "false"
      mark_done:
        meaning: "Mark a task done."
        use_when: "The task is finished."
        context: []
        undo: irreversible
        effects:
          - set:
              done: "true"
"#;
        compile_full(&Inputs { ontology: yaml.to_string(), bindings: None, connectors: Default::default() }).expect("valid model")
    }

    #[test]
    fn acting_identifies_only_makes_and_writes() {
        let compiled = compiled_model();
        let checker = Checker::new(&compiled.ontology, None, &compiled.profiles);
        checker.run();
        let acting = Acting::new(&compiled, &checker);
        let create = &compiled.ontology.object_types["Task"].actions["create_task"];
        let mark = &compiled.ontology.object_types["Task"].actions["mark_done"];
        assert!(acting.only_makes("Task", create));
        assert!(!acting.only_makes("Task", mark));
        let (members, created) = acting.writes("Task", create);
        assert!(created.contains("Task"));
        assert!(members.contains(&("Task".to_string(), "title".to_string())));
        let (members_mark, created_mark) = acting.writes("Task", mark);
        assert!(created_mark.is_empty());
        assert!(members_mark.contains(&("Task".to_string(), "done".to_string())));
    }

    #[test]
    fn problem_display_never_quotes_stored_values() {
        let p = Problem::refused("frozen", "This would change a finalized record.", "Use a correction action.");
        assert_eq!(p.to_string(), "This would change a finalized record.");
    }
}
