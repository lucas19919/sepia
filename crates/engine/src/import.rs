//! Moving in: records from a CSV or an XLSX, into a type Sepia owns. Each row runs the type's own create action as the
//! person, so an import makes only what they could make one at a time. Matching is `query` as them, so it never says
//! whether a record they can't read exists. The file's contents are never logged.

use crate::tools::{Tool, Who};
use crate::actors::Actor;
use crate::engine::{Audited, Engine, Refusal};
use crate::sheets::{self, Cell, How, Table};
use crate::tools::optional_string;
pub use sepia_core::values::*;
use sepia_ontology::model::{Action, Effect};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::time::{Duration, Instant};

/// The most records of a type an import compares its rows with, or looks a named record up among.
const MOST_COMPARED: i64 = 100_000;

/// How many rows a dry run shows in full. Every problem is listed, up to [`MOST_LISTED`].
const SHOWN_ROWS: usize = 50;

/// The most problems, duplicates or refusals an answer lists. The counts are always whole.
const MOST_LISTED: usize = 200;

/// A query's largest page.
const PAGE: i64 = 200;

/// The most rows an import makes in one transaction, which commits once with each row's line on the audit log.
const CHUNK_ROWS: usize = 200;

/// The most rows whose runs are written together (`Acting::only_makes`). A chunk of them starts at `CHUNK_ROWS` and
/// doubles each time it's saved.
const MOST_TOGETHER: usize = 1600;

/// A chunk this small that can't be written together goes row by row, which finds the one that can't be made.
const FEW: usize = 16;

/// How long a chunk takes rows before it commits, whatever its size, so what's made shows soon.
const CHUNK_TIME: Duration = Duration::from_millis(500);

/// The largest file an import takes: as large as a file put on a record.
pub const MOST_BYTES: usize = crate::tools::attachments::MOST_BYTES;

/// What a file's cells say of how it writes its numbers and money, beyond what the person gives.
fn reading_of<'a>(table: &Table, args: &'a Value) -> Reading<'a> {
    // An amount with one or two digits after its last mark says which mark it uses for decimals.
    let (mut commas, mut dots) = (0usize, 0usize);
    let (mut han, mut kana) = (false, false);
    let mut look = |t: &str| {
        han |= t.chars().any(|c| matches!(c as u32, 0x4E00..=0x9FFF));
        kana |= t.chars().any(|c| matches!(c as u32, 0x3041..=0x30FF) || c == '円');
        let digits: String = t.chars().filter(|c| c.is_ascii_digit() || matches!(c, ',' | '.')).collect();
        if !digits.starts_with(|c: char| c.is_ascii_digit()) || t.chars().filter(|c| c.is_alphabetic()).count() > 4 || t.contains(['/', ':', '@']) {
            return;
        }
        let Some(at) = digits.rfind([',', '.']) else { return };
        let mark = &digits[at..=at];
        if matches!(digits.len() - at, 2 | 3) && digits.matches(mark).count() == 1 {
            if mark == "," { commas += 1 } else { dots += 1 }
        }
    };
    table.headers.iter().for_each(|h| look(h));
    for (_, cells) in table.rows.iter().take(2000) {
        for cell in cells {
            if let Cell::Text(t) = cell {
                look(t);
            }
        }
    }
    let decimal_comma = match (commas > 0, dots > 0) {
        (true, false) => true,
        (false, true) => false,
        _ => table.delimiter == Some(';'),
    };
    Reading { decimal_comma, currency: optional_string(args, "currency"), from_1904: table.from_1904, order: None, yuan: han && !kana }
}

/// Leaves out a file's last row when it's clearly the total of the ones above it: a word such as `Total` beside nothing
/// but numbers, one of which its column adds up to, or in a row emptier than the rest.
fn leave_out_total(table: &mut Table, reading: Reading<'_>) {
    let Some((line, last)) = table.rows.last().filter(|_| !table.more && table.rows.len() > 1) else { return };
    let amount = |c: &Cell| match c {
        Cell::Number(n) => Some(*n),
        Cell::Text(t) => parse_number(t, reading.decimal_comma).or_else(|| parse_money(c, Reading { currency: Some("EUR"), ..reading }).ok().and_then(|m| m["amount"].as_f64())),
        _ => None,
    };
    let said = |c: &Cell| {
        let text = c.text();
        // `Total: 45` says both in one cell.
        let word = text.trim_end_matches(|c: char| c.is_ascii_digit() || matches!(c, ' ' | ':' | '.' | ','));
        matches!(c, Cell::Text(_)) && crate::lexicon::is("total", word)
    };
    let filled: Vec<&Cell> = last.iter().filter(|c| !c.is_empty()).collect();
    if !filled.iter().any(|c| said(c)) || !filled.iter().all(|c| said(c) || amount(c).is_some()) {
        return;
    }
    let above = &table.rows[..table.rows.len() - 1];
    let mut widths: Vec<usize> = above.iter().map(|(_, r)| r.iter().filter(|c| !c.is_empty()).count()).collect();
    widths.sort_unstable();
    let emptier = filled.len() < widths[widths.len() / 2] && widths[widths.len() / 2] > 1;
    let adds_up = last.iter().enumerate().any(|(i, c)| {
        amount(c).filter(|_| !said(c)).is_some_and(|n| {
            let sum: f64 = above.iter().filter_map(|(_, r)| amount(&r[i])).sum();
            (sum - n).abs() < 0.01 + n.abs() * 1e-9
        })
    });
    if emptier || adds_up {
        table.total_row = Some(*line);
        table.total -= 1;
        table.rows.pop();
    }
}

/// A value as it's compared to find what's already there: text without case, extra spaces or what nobody can see, and
/// with its accents joined to their letters.
fn compared(v: &Value) -> String {
    match v {
        Value::String(s) => crate::text::compared(s),
        Value::Object(o) if o.contains_key("untrusted_text") => compared(&o["untrusted_text"]),
        other => other.to_string(),
    }
}

// --- The tool -------------------------------------------------------------------------------------------------------

/// The file an import was given, read: its name, and its rows under their headers.
pub(crate) fn read_file(args: &Value, content: &str) -> Result<(String, Table), Refusal> {
    use base64::Engine as _;
    if content.len() > MOST_BYTES / 3 * 4 + 8 {
        return Err(refused("too_big", "The file is larger than 25 MB, the most an import takes.", "Split it into smaller files, and import each."));
    }
    let bytes = base64::engine::general_purpose::STANDARD.decode(content.trim()).map_err(|_| refused("bad_file", "The file couldn't be read: it isn't base64.", "Send the file's bytes as `content_base64`."))?;
    let name = optional_string(args, "name").unwrap_or("file").to_string();
    let mut table = sheets::read(&name, &bytes, &how_of(args)).map_err(|why| refused("bad_file", why, "Fix the file, then try again."))?;
    let reading = reading_of(&table, args);
    leave_out_total(&mut table, reading);
    Ok((name, table))
}

/// How the person says the file is to be read.
pub(crate) fn how_of(args: &Value) -> How<'_> {
    How { sheet: optional_string(args, "sheet"), encoding: optional_string(args, "encoding"), header_row: args.get("header_row").and_then(Value::as_u64).map(|n| n as usize) }
}

/// The first of a list of rows, and how many there are, for an answer to say.
fn some(rows: &[usize]) -> Value {
    if rows.is_empty() { Value::Null } else { json!({ "rows": rows.iter().take(5).collect::<Vec<_>>(), "count": rows.len() }) }
}

/// What an answer says of the file itself.
fn file_of(table: &Table, name: &str) -> Value {
    let encodings: Vec<Value> = table.encodings.iter().map(|r| json!({ "encoding": r.encoding, "called": r.called, "sample": r.sample })).collect();
    json!({
        "name": name, "called": crate::drop::called(name), "kind": table.kind, "sheets": table.sheets, "sheet": table.sheet, "delimiter": table.delimiter.map(String::from),
        "rows": table.rows.len(), "more": table.more, "left_out": table.total - table.rows.len(),
        // What Sepia worked out or left out, for the person to see, and to correct with `header_row` or `encoding`.
        "header_row": table.header_row, "header_found": table.header_found,
        "first_rows": table.first_rows.iter().map(|(row, cells)| json!({ "row": row, "cells": cells })).collect::<Vec<_>>(),
        "encoding": table.encoding, "encoding_called": table.encoding_called, "encodings": encodings,
        "hidden": some(&table.hidden), "quotes": some(&table.quotes), "total_row": table.total_row,
    })
}

fn refused(code: &str, message: impl Into<String>, fix: impl Into<String>) -> Refusal {
    Refusal::new(code, message, fix)
}

/// Whether any text of a request holds a NUL, which Postgres can't keep in its text or its JSON.
fn holds_nul(v: &Value) -> bool {
    match v {
        Value::String(s) => s.contains('\0'),
        Value::Array(items) => items.iter().any(holds_nul),
        Value::Object(map) => map.iter().any(|(k, v)| k.contains('\0') || holds_nul(v)),
        _ => false,
    }
}

/// What happened to one row.
enum Row {
    New(Map<String, Value>),
    Duplicate(String),
    Repeated(usize),
    Problem(String),
}

/// What came of a chunk of an import's rows, once it committed.
#[derive(Default)]
struct Chunk {
    took: usize,
    done: usize,
    waiting: usize,
    made: Vec<Value>,
    refusals: Vec<Value>,
    /// A change to the model was published, so none of these were made, and they need the new one.
    moved: bool,
    /// One of these has to go alone, so none of them were made.
    apart: bool,
}

impl Engine<'_> {
    /// An import: a dry run, or the rows made one action at a time. It's logged as one call, with what came of it,
    /// beside each read and each run it made.
    pub(crate) fn import(&mut self, actor: &Actor, args: &Value, started: Instant) -> Value {
        let outcome = self.import_file(actor, args);
        let compartments = actor.clearance.compartments.iter().cloned().collect();
        let audited = Audited { id: &actor.id, level: actor.clearance.level as i32, compartments, via: actor.via.as_deref() };
        self.finish(audited, "import", args, outcome, Vec::new(), Vec::new(), None, started)
    }

    /// The types a person may import into: types Sepia owns, that they may read, with an action that makes a record of
    /// the type without one to start from, which they may run.
    pub(crate) fn importable(&self, actor: &Actor) -> Vec<(String, String)> {
        let mut out = Vec::new();
        for ty in &self.owned {
            if !self.can_read_type(actor, ty) {
                continue;
            }
            let Some(t) = self.compiled.ontology.object_types.get(ty) else { continue };
            for (name, action) in &t.actions {
                let makes = action.target == "none" && action.effects.iter().any(|e| matches!(e, Effect::Create { ty: made, .. } if made == ty));
                if makes && actor.clearance.covers(&self.run_need(ty, name)) {
                    out.push((ty.clone(), name.clone()));
                }
            }
        }
        out
    }

    fn describe_import(&self, ty: &str, name: &str, action: &Action) -> Value {
        let t = &self.compiled.ontology.object_types[ty];
        let params: Vec<Value> = action
            .params
            .iter()
            .map(|(p, def)| {
                let record = self.compiled.ontology.object_types.contains_key(&def.ty);
                json!({ "name": p, "type": if record { "record" } else { def.ty.as_str() }, "of": if record { Some(&def.ty) } else { None }, "required": def.required, "meaning": def.meaning, "values": def.values, "matchable": t.properties.contains_key(p) && !record })
            })
            .collect();
        json!({ "type": ty, "meaning": t.meaning, "title": t.title, "action": name, "action_meaning": action.meaning, "params": params })
    }

    fn import_file(&mut self, actor: &Actor, args: &Value) -> Result<Value, Refusal> {
        let dry_run = args.get("dry_run").and_then(Value::as_bool).unwrap_or(true);
        // The import's own line on the audit log comes last, so what can't be kept on it is refused before any row is
        // made, rather than after.
        if holds_nul(args) {
            return Err(refused("bad_argument", "The request holds a character that can't be kept.", "Take the NUL character out of the file's name, the columns or the key, then try again."));
        }
        // Making records is for a person or an agent, as itself, like running the action one row at a time.
        if !dry_run && ((actor.kind == "person" && actor.via.is_some()) || actor.kind == crate::channels::CHANNEL || actor.kind == crate::dashboards::EMBED) {
            return Err(refused("reads_only", "This only reads. Importing is for the person to do.", "Do a dry run to check the file, and leave the import to them."));
        }
        let importable = self.importable(actor);

        // A file with nothing in it is still a file, not a question about what may be imported.
        if args.get("content_base64").and_then(Value::as_str).is_some_and(str::is_empty) {
            return Err(refused("bad_file", sheets::EMPTY, "Export it again, and check it has rows before dropping it."));
        }

        // Without a file, it says what may be imported into, and how.
        let Some(content) = optional_string(args, "content_base64") else {
            let types: Vec<Value> = importable.iter().map(|(ty, name)| self.describe_import(ty, name, &self.compiled.ontology.object_types[ty].actions[name])).collect();
            return Ok(json!({ "types": types, "most_rows": sheets::MOST_ROWS, "most_bytes": MOST_BYTES }));
        };

        // A file without a type is read, to say what's in it and which types it fits, or drafted as a new type.
        let drafting = args.get("draft").and_then(Value::as_bool).unwrap_or(false);
        if drafting || optional_string(args, "type").is_none() {
            if drafting && !crate::manager::may_change(self, actor) {
                return Err(refused("not_a_model_manager", "Drafting a new type is for people who look after the model, which their role says by giving them Build.", "Bring the file into a type that's there, or ask whoever looks after the model."));
            }
            let (name, table) = read_file(args, content)?;
            let reading = reading_of(&table, args);
            let profile = crate::drop::profile(&table, reading);
            let columns: Vec<Value> = profile.iter().map(crate::drop::Column::shown).collect();
            let mut answer = json!({ "file": file_of(&table, &name), "profile": columns, "may_change": crate::manager::may_change(self, actor) });
            if drafting {
                answer["draft"] = self.draft_type(actor, &name, &table, reading, true)?;
                return Ok(answer);
            }
            // The plan: the type that fits best, with the dry run into it as Sepia matches it, or else a new type drafted
            // from the file, for someone who may make one. Nothing is made.
            let mut fits = self.fits(&importable, &profile, &name);
            if fits.is_empty() {
                fits.extend(self.type_with_a_model(actor, &importable, &profile));
            }
            answer["types"] = json!(importable.iter().map(|(ty, a)| self.describe_import(ty, a, &self.compiled.ontology.object_types[ty].actions[a])).collect::<Vec<_>>());
            answer["into"] = Value::Null;
            if let Some(best) = fits.first() {
                let mut planned = args.clone();
                if let Some(given) = planned.as_object_mut() {
                    given.insert("type".to_string(), best["type"].clone());
                    given.insert("action".to_string(), best["action"].clone());
                    given.insert("dry_run".to_string(), json!(true));
                }
                let mut checked = self.import_file(actor, &planned)?;
                // Each row's own answer is for one file's dialog: the plan keeps to the counts and the problems.
                if let Some(c) = checked.as_object_mut() {
                    c.remove("rows");
                }
                answer["into"] = best["type"].clone();
                answer["checked"] = checked;
            } else if answer["may_change"] == true {
                answer["draft"] = self.draft_type(actor, &name, &table, reading, true)?;
            }
            answer["fits"] = json!(fits);
            return Ok(answer);
        }

        // The type and the action, which must be one the person may run to make a record of a type Sepia owns.
        let ty = optional_string(args, "type").ok_or_else(|| refused("missing_argument", "Say which type to import into.", "Give `type`, one of the types the import lists without a file."))?.to_string();
        self.readable_type_of(actor, &ty)?;
        if !self.owned.contains(&ty) {
            return Err(refused("not_owned", format!("{ty} is filled from a source, so its records can't be imported: the next sync would disagree with them."), "Import into a type Sepia keeps itself, or add the records in the source."));
        }
        let mine: Vec<&String> = importable.iter().filter(|(t, _)| *t == ty).map(|(_, a)| a).collect();
        let action_name = match optional_string(args, "action") {
            Some(a) if mine.iter().any(|m| *m == a) => a.to_string(),
            Some(a) => return Err(refused("unknown_action", format!("There's no action `{a}` that you can run to make a {ty}."), format!("Leave `action` out, or give one of: {}.", mine.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")))),
            None if mine.len() == 1 => mine[0].clone(),
            None if mine.is_empty() => return Err(refused("cant_make", format!("You can't make a {ty}, so you can't import any."), "Ask whoever looks after the model who may make them.")),
            None => return Err(refused("which_action", format!("There's more than one way to make a {ty}."), format!("Give `action`, one of: {}.", mine.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")))),
        };
        let compiled = self.compiled;
        let t = &compiled.ontology.object_types[&ty];
        let action = &t.actions[&action_name];

        let (name, table) = read_file(args, content)?;
        let reading = reading_of(&table, args);
        let profile = crate::drop::profile(&table, reading);

        // Which column fills which parameter: as given, or as Sepia matches them, by name or by the same thing said in
        // other words or another language, with a model's help where one is set.
        let matched = self.matched(actor, &ty, &action_name, &table, &profile);
        let mut mapping: BTreeMap<String, String> = BTreeMap::new();
        match args.get("columns") {
            Some(Value::Object(given)) => {
                for (param, column) in given {
                    if !action.params.contains_key(param) {
                        return Err(refused("unknown_param", format!("`{action_name}` has no parameter `{param}`."), format!("Map the columns to its parameters: {}.", action.params.keys().cloned().collect::<Vec<_>>().join(", "))));
                    }
                    match column {
                        Value::Null => {}
                        Value::String(c) if c.is_empty() => {}
                        Value::String(c) if table.headers.contains(c) => {
                            mapping.insert(param.clone(), c.clone());
                        }
                        Value::String(c) => return Err(refused("unknown_column", format!("The file has no column `{c}`."), format!("Its columns are: {}.", table.headers.join(", ")))),
                        _ => return Err(refused("bad_argument", "`columns` maps each parameter to a column's name.", "Give `columns` as {\"parameter\": \"column\"}.")),
                    }
                }
            }
            None | Some(Value::Null) => {
                for f in matched.fills.iter().filter(|f| f.taken) {
                    mapping.insert(f.field.clone(), f.column.clone());
                }
            }
            Some(_) => return Err(refused("bad_argument", "`columns` maps each parameter to a column's name.", "Give `columns` as {\"parameter\": \"column\"}.")),
        }
        // The type's fields the file fills that the action doesn't take yet, which a change can let it take, and the
        // columns that fill nothing, offered as new fields.
        let used: Vec<&String> = mapping.values().collect();
        let not_taken: BTreeMap<String, String> = matched.fills.iter().filter(|f| !f.taken && !used.contains(&&f.column)).map(|f| (f.field.clone(), f.column.clone())).collect();
        let offered: Vec<Value> = profile.iter().filter(|c| c.filled > 0 && !used.contains(&&c.name) && !not_taken.values().any(|v| *v == c.name)).map(crate::drop::offered).collect();
        // What each value of a list means among the field's values: as Sepia or the model found it, and as given.
        let mut lists: BTreeMap<String, BTreeMap<String, Option<String>>> = BTreeMap::new();
        let mut allowed_in: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for (field, column) in mapping.iter().chain(not_taken.iter()) {
            let allowed = match (action.params.get(field), t.properties.get(field)) {
                (Some(p), _) if p.ty == "enum" => &p.values,
                (None, Some(p)) if p.ty == "enum" => &p.values,
                _ => continue,
            };
            let same_column = matched.fills.iter().any(|f| f.field == *field && f.column == *column);
            let mut map = match matched.values.get(field) {
                Some(map) if same_column => map.clone(),
                _ => crate::drop::value_map(&table, column, allowed),
            };
            for (value, to) in args.get("values").and_then(|v| v.get(field)).and_then(Value::as_object).into_iter().flatten() {
                let to = match to {
                    Value::Null => None,
                    Value::String(v) if v.is_empty() => None,
                    Value::String(v) if allowed.contains(v) => Some(v.clone()),
                    _ => return Err(refused("bad_value", format!("{} has no value {to}.", crate::drop::words(field)), format!("Give one of: {}, or null to leave it empty.", allowed.join(", ")))),
                };
                map.insert(value.clone(), to);
            }
            lists.insert(field.clone(), map);
            allowed_in.insert(field.clone(), allowed.clone());
        }
        let unmapped: Vec<String> = action.params.iter().filter(|(p, def)| def.required && !mapping.contains_key(*p)).map(|(p, _)| p.clone()).collect();

        // What makes a row the same record as one already there: as given, or the type's title if a column fills it.
        let match_on: Vec<String> = match args.get("match_on") {
            Some(Value::Array(names)) => {
                let mut out = Vec::new();
                for n in names {
                    let n = n.as_str().unwrap_or_default();
                    let fits = mapping.contains_key(n) && t.properties.contains_key(n) && !compiled.ontology.object_types.contains_key(&action.params[n].ty);
                    if !fits {
                        return Err(refused("bad_match", format!("Rows can't be matched on `{n}`."), "Match on parameters that a column fills and that the type keeps as a value of its own, such as its name or email."));
                    }
                    out.push(n.to_string());
                }
                out
            }
            None | Some(Value::Null) => {
                if mapping.contains_key(&t.title) && t.properties.contains_key(&t.title) {
                    vec![t.title.clone()]
                } else {
                    Vec::new()
                }
            }
            Some(_) => return Err(refused("bad_argument", "`match_on` is a list of parameters.", "Give `match_on` as [\"name\"], or [] to match nothing.")),
        };

        let mut about = self.about_file(&table, &name, &ty, &action_name, action, &mapping, &match_on, &unmapped);
        // Each column as the file's reader saw it, for the person to see an example of each and what a new field from
        // it would be, and whether they may add one.
        about["profile"] = json!(profile.iter().map(crate::drop::Column::shown).collect::<Vec<_>>());
        about["may_change"] = json!(crate::manager::may_change(self, actor));
        about["not_taken"] = json!(not_taken);
        about["offered"] = json!(offered);
        // A list's values as they're read: those written another way than the field's, and those that mean none of
        // them, which are left empty unless the field needs one, said here rather than dropped.
        let said: BTreeMap<&String, BTreeMap<&String, &Option<String>>> = lists
            .iter()
            .map(|(field, map)| (field, map.iter().filter(|(v, to)| to.as_ref().is_none_or(|to| squashed(to) != squashed(v))).collect::<BTreeMap<_, _>>()))
            .filter(|(_, map)| !map.is_empty())
            .collect();
        about["values"] = json!(said);
        about["allowed"] = json!(allowed_in.iter().filter(|(field, _)| said.contains_key(field)).collect::<BTreeMap<_, _>>());

        // Which comes first in each column of days, the day or the month: as the column says, or as given. A column that
        // would read either way is asked about once, and read day first until it's said.
        let mut orders: BTreeMap<&String, Option<Order>> = BTreeMap::new();
        let mut asked: Vec<Value> = Vec::new();
        for (field, column) in &mapping {
            if !matches!(action.params[field].ty.as_str(), "date" | "timestamp") {
                continue;
            }
            let at = table.headers.iter().position(|h| h == column).expect("mapped to a header");
            let given = match args.get("dates").and_then(|d| d.get(column)).and_then(Value::as_str) {
                Some("day") => Some(Order::Day),
                Some("month") => Some(Order::Month),
                Some(_) => return Err(refused("bad_argument", "`dates` says which comes first in a column's dates.", "Give `dates` as {\"column\": \"day\"} or {\"column\": \"month\"}.")),
                None => None,
            };
            let texts: Vec<String> = table.rows.iter().filter_map(|(_, cells)| if let Cell::Text(t) = &cells[at] { Some(t.clone()) } else { None }).collect();
            let order = match (dates_in(texts.iter().map(String::as_str)), given) {
                (Dates::Clear(Some(order)), _) => Some(order),
                (Dates::Clear(None), given) => given,
                (Dates::Either(example), given) => {
                    let mut one = both_ways(&example);
                    one["column"] = json!(column);
                    one["given"] = json!(given.map(|g| if g == Order::Day { "day" } else { "month" }));
                    asked.push(one);
                    given.or(Some(Order::Day))
                }
            };
            orders.insert(column, order);
        }
        about["dates"] = json!(asked);

        if !unmapped.is_empty() {
            if dry_run {
                let mut answer = about;
                answer["ready"] = json!(false);
                return Ok(answer);
            }
            return Err(refused("unmapped", format!("No column fills {}, which every {ty} needs.", unmapped.join(", ")), "Map a column to each of them, then import."));
        }
        // What the file leaves open is the person's to say before anything is made.
        if !dry_run {
            if let Some(one) = asked.iter().find(|a| a["given"].is_null()) {
                let (column, example) = (one["column"].as_str().unwrap_or_default(), one["example"].as_str().unwrap_or_default());
                return Err(refused("which_dates", format!("The dates in {column} could be read either way, such as {example}."), format!("Say which comes first: give `dates` as {{\"{column}\": \"day\"}} or \"month\".")));
            }
            if !table.encodings.is_empty() {
                return Err(refused("which_encoding", "It isn't clear which alphabet the file was saved in, so its letters may be read wrong.", format!("Look at the samples in a dry run, and give `encoding`, one of: {}.", table.encodings.iter().map(|r| r.encoding).collect::<Vec<_>>().join(", "))));
            }
        }
        let key = if dry_run { None } else { Some(optional_string(args, "key").ok_or_else(|| refused("missing_argument", "An import needs a `key`, so trying it again can't make anything twice.", "Give `key`, one of your own for this import."))?.to_string()) };

        // The records a row may name, by title, among those the person may read.
        let mut named: HashMap<String, HashMap<String, Vec<String>>> = HashMap::new();
        for (param, def) in &action.params {
            if mapping.contains_key(param) && compiled.ontology.object_types.contains_key(&def.ty) && !named.contains_key(&def.ty) {
                let titles = self.titles_of(actor, &def.ty)?;
                named.insert(def.ty.clone(), titles);
            }
        }
        // What's already there, by what rows are matched on, among the records the person may read.
        let existing = if match_on.is_empty() { HashMap::new() } else { self.existing(actor, &ty, &match_on)? };

        // Each row: its values, then whether it's new.
        let acting = sepia_actions::Acting::new(compiled, &self.checker);
        let together = actor.kind == "person" && actor.via.is_none() && acting.only_makes(&ty, action);
        let mut seen: HashMap<String, usize> = HashMap::new();
        let mut rows: Vec<(usize, Row)> = Vec::with_capacity(table.rows.len());
        // Where a cell stands for nothing, such as `N/A`, it's left empty, and said.
        let mut nothing: BTreeMap<String, usize> = BTreeMap::new();
        // Each mapped parameter with its column's place, and whether it holds a name.
        let mapped: Vec<(&String, &String, usize, bool)> = mapping
            .iter()
            .map(|(param, column)| {
                let at = table.headers.iter().position(|h| h == column).expect("mapped to a header");
                let naming = *param == t.title || compiled.ontology.object_types.contains_key(&action.params[param].ty) || crate::drop::is_a_name(column);
                (param, column, at, naming)
            })
            .collect();
        for (line, cells) in &table.rows {
            let row = (|| {
                let mut params = Map::new();
                for (param, column, at, naming) in &mapped {
                    let (param, column) = (*param, *column);
                    let def = &action.params[param];
                    let cell = &cells[*at];
                    let kind = if compiled.ontology.object_types.contains_key(&def.ty) { "string" } else { def.ty.as_str() };
                    if let Cell::Text(text) = cell
                        && is_nothing(text, kind, *naming)
                        && !def.values.contains(text)
                    {
                        *nothing.entry(text.trim().to_string()).or_default() += 1;
                        continue;
                    }
                    let reading = Reading { order: orders.get(column).copied().flatten(), ..reading };
                    if compiled.ontology.object_types.contains_key(&def.ty) {
                        if cell.is_empty() {
                            continue;
                        }
                        let text = cell.text();
                        let object = if text.starts_with(&format!("{}/", def.ty)) {
                            text
                        } else {
                            match named.get(&def.ty).and_then(|by| by.get(&compared(&json!(text)))).map(Vec::as_slice) {
                                Some([one]) => one.clone(),
                                Some(many) if many.len() > 1 => return Row::Problem(format!("{column}: {} records of {} are called `{text}`, so it isn't clear which. Write its id instead, as {}/id.", many.len(), def.ty, def.ty)),
                                _ => return Row::Problem(format!("{column}: there's no {} you can read called `{text}`.", def.ty)),
                            }
                        };
                        params.insert(param.clone(), json!(object));
                        continue;
                    }
                    if let Some(meant) = lists.get(param).and_then(|map| map.get(&cell.text())) {
                        match meant {
                            Some(v) => {
                                params.insert(param.clone(), json!(v));
                                continue;
                            }
                            None if !def.required => continue,
                            None => {}
                        }
                    }
                    match value_of(cell, &def.ty, &def.values, reading) {
                        Ok(Some(v)) => {
                            params.insert(param.clone(), v);
                        }
                        Ok(None) => {}
                        Err(why) => return Row::Problem(format!("{column}: {why}")),
                    }
                }
                if let Err(problem) = acting.check_params(action, Some(&Value::Object(params.clone()))) {
                    let said = match problem {
                        sepia_actions::Problem::Refused { message, .. } => message,
                        _ => "It couldn't be checked.".to_string(),
                    };
                    return Row::Problem(said);
                }
                if !match_on.is_empty() && match_on.iter().all(|m| params.get(m).is_some()) {
                    let key: Vec<String> = match_on.iter().map(|m| compared(&params[m])).collect();
                    let key = key.join("\u{1f}");
                    if let Some(object) = existing.get(&key) {
                        return Row::Duplicate(object.clone());
                    }
                    if let Some(first) = seen.get(&key) {
                        return Row::Repeated(*first);
                    }
                    seen.insert(key, *line);
                }
                Row::New(params)
            })();
            rows.push((*line, row));
        }

        let count = |f: fn(&Row) -> bool| rows.iter().filter(|(_, r)| f(r)).count();
        let counts = json!({
            "new": count(|r| matches!(r, Row::New(_))),
            "duplicate": count(|r| matches!(r, Row::Duplicate(_))),
            "repeated": count(|r| matches!(r, Row::Repeated(_))),
            "problem": count(|r| matches!(r, Row::Problem(_))),
        });
        let mut problems = Vec::new();
        let mut duplicates = Vec::new();
        for (line, row) in &rows {
            match row {
                Row::Problem(why) if problems.len() < MOST_LISTED => problems.push(json!({ "row": line, "problem": why })),
                Row::Duplicate(of) if duplicates.len() < MOST_LISTED => duplicates.push(json!({ "row": line, "duplicate_of": of })),
                Row::Repeated(first) if duplicates.len() < MOST_LISTED => duplicates.push(json!({ "row": line, "repeats_row": first })),
                _ => {}
            }
        }
        let mut answer = about;
        let mut nothing: Vec<(String, usize)> = nothing.into_iter().collect();
        nothing.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        answer["nothing"] = json!(nothing.iter().take(5).map(|(text, count)| json!({ "text": text, "count": count })).collect::<Vec<_>>());
        answer["ready"] = json!(true);
        answer["counts"] = counts;
        answer["problems"] = json!(problems);
        answer["duplicates"] = json!(duplicates);

        let Some(key) = key else {
            let shown: Vec<Value> = rows
                .iter()
                .take(SHOWN_ROWS)
                .map(|(line, row)| match row {
                    Row::New(params) => json!({ "row": line, "state": "new", "params": params }),
                    Row::Duplicate(of) => json!({ "row": line, "state": "duplicate", "duplicate_of": of }),
                    Row::Repeated(first) => json!({ "row": line, "state": "repeated", "repeats_row": first }),
                    Row::Problem(why) => json!({ "row": line, "state": "problem", "problem": why }),
                })
                .collect();
            answer["dry_run"] = json!(true);
            answer["rows"] = json!(shown);
            return Ok(answer);
        };

        // Rows go in chunks, each a transaction with a savepoint for each row, so a refused row is undone alone. A
        // chunk closes after CHUNK_ROWS or CHUNK_TIME, since nothing else is logged while it's open. A chunk that can't
        // commit goes again one row at a time.
        let (mut made, mut waiting, mut refusals, mut refused_rows) = (Vec::new(), 0usize, Vec::new(), 0usize);
        let mut done = 0usize;
        let new: Vec<(usize, Map<String, Value>)> = rows.into_iter().filter_map(|(line, row)| if let Row::New(params) = row { Some((line, params)) } else { None }).collect();
        let (mut next, mut singly, mut failing) = (0usize, 0usize, 0usize);
        let mut stopped = None;
        // Where a row does no more than make a record, a chunk's rows are checked one by one and written together. If any
        // of them can't be made, none is, and half as many go next. The last few go row by row, up to `alone`, so the one
        // that can't be made is refused by itself.
        let (mut size, mut alone) = (CHUNK_ROWS, 0usize);
        while next < new.len() {
            let going = together && next >= alone;
            let most = if going {
                size
            } else if next < singly {
                1
            } else {
                CHUNK_ROWS.min(if together { alone - next } else { CHUNK_ROWS })
            };
            let chunk = match self.import_chunk(actor, &name, &ty, &action_name, &key, &new[next..], most, going) {
                Ok(chunk) if chunk.apart => {
                    alone = next + CHUNK_ROWS;
                    continue;
                }
                Ok(chunk) => chunk,
                Err((took, _)) if going && took > 0 && !self.client.is_closed() => {
                    if took > FEW {
                        size = took / 2;
                    } else {
                        alone = next + took;
                    }
                    continue;
                }
                Err((took, refusal)) => {
                    if self.client.is_closed() || took == 0 || failing >= CHUNK_ROWS {
                        return Err(refused(
                            &refusal.code,
                            format!("The import stopped at row {}: that part of the file couldn't be saved, so none of it was made. {done} rows before it were made.", new[next].0),
                            "Import the file again with the same key: what's already made is matched and skipped, and the rest is made.",
                        ));
                    }
                    if took > 1 {
                        singly = next + took;
                        continue;
                    }
                    failing += 1;
                    refused_rows += 1;
                    if refusals.len() < MOST_LISTED {
                        refusals.push(json!({ "row": new[next].0, "error": refusal.code, "message": "This row couldn't be saved, so it wasn't made.", "fix": "Check the row in the file, or add it in Sepia by hand." }));
                    }
                    next += 1;
                    continue;
                }
            };
            failing = 0;
            next += chunk.took;
            if going {
                size = (size * 2).min(MOST_TOGETHER);
            }
            // What committed is told to the screens open on the type, once for the chunk.
            self.announce("run_action", &json!({ "type": ty, "action": action_name }));
            done += chunk.done;
            waiting += chunk.waiting;
            made.extend(chunk.made.into_iter().take(MOST_LISTED.saturating_sub(made.len())));
            refused_rows += chunk.refusals.len();
            refusals.extend(chunk.refusals.into_iter().take(MOST_LISTED.saturating_sub(refusals.len())));
            if chunk.moved {
                stopped = Some(json!({
                    "row": new[next].0,
                    "message": "A change to the model was published while this file was going in, so it stopped at this row.",
                    "fix": "Import the file again with the same key: what's already made is matched and skipped, and the rest is made.",
                }));
                break;
            }
        }
        answer["dry_run"] = json!(false);
        answer["done"] = json!(done);
        answer["waiting"] = json!(waiting);
        answer["refused"] = json!(refused_rows);
        answer["made"] = json!(made);
        answer["refusals"] = json!(refusals);
        if let Some(stopped) = stopped {
            answer["stopped"] = stopped;
        }
        Ok(answer)
    }

    /// Makes the next rows of an import, `most` at the most, in one transaction, each a savepoint in it, or all of them
    /// written `together` at its end. What came of them is given only once they've committed: a chunk that couldn't be
    /// is rolled back, and gives how many rows it had taken, or none if it couldn't begin.
    #[allow(clippy::too_many_arguments)]
    fn import_chunk(&mut self, actor: &Actor, file: &str, ty: &str, action: &str, key: &str, rows: &[(usize, Map<String, Value>)], most: usize, together: bool) -> Result<Chunk, (usize, Refusal)> {
        let rows = &rows[..most.min(rows.len())];
        let key_of = |line: usize| format!("import:{key}:{line}");
        if let Err(error) = self.begin_chunk(actor, file, rows.iter().map(|(line, _)| key_of(*line)).collect()) {
            self.undo_chunk();
            return Err((0, error.into()));
        }
        if together {
            let mut named: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
            let records = self.compiled.ontology.object_types[ty].actions[action].params.iter().filter(|(_, p)| self.compiled.ontology.object_types.contains_key(&p.ty));
            for (param, _) in records {
                for (ty, id) in rows.iter().filter_map(|(_, params)| params.get(param)?.as_str()?.split_once('/')) {
                    named.entry(ty).or_default().insert(id);
                }
            }
            if let Err(refusal) = self.go_together(actor, rows.len(), &named) {
                self.undo_chunk();
                return Err((rows.len(), refusal));
            }
        }
        let opened = Instant::now();
        let mut chunk = Chunk::default();
        for (line, params) in rows {
            if chunk.took > 0 && opened.elapsed() >= CHUNK_TIME {
                break;
            }
            chunk.took += 1;
            let one = json!({ "type": ty, "action": action, "params": params, "reason": format!("Imported from {file}, row {line}."), "key": key_of(*line) });
            let ran = self.call(actor, "run_action", &one);
            // Nothing is wrong with the row: every one after it would be refused too, until the new model answers.
            if ran["error"] == "model_mismatch" {
                self.undo_chunk();
                return Ok(Chunk { moved: true, ..Default::default() });
            }
            // Nor here: it only can't go with the others.
            if self.chunk.as_ref().and_then(|chunk| chunk.together.as_ref()).is_some_and(|together| together.apart) {
                self.undo_chunk();
                return Ok(Chunk { apart: true, ..Default::default() });
            }
            if let Some(code) = ran.get("error") {
                chunk.refusals.push(json!({ "row": line, "error": code, "message": ran["message"], "fix": ran["fix"] }));
                continue;
            }
            match ran["state"].as_str() {
                Some("done") => {
                    chunk.done += 1;
                    let object = ran["changed"].as_array().and_then(|c| c.iter().find(|c| c["created"] == true)).and_then(|c| c["object"].as_str());
                    if let Some(object) = object {
                        chunk.made.push(json!({ "row": line, "object": object }));
                    }
                }
                _ => chunk.waiting += 1,
            }
        }
        match self.save_chunk(ty, action) {
            Ok(true) => Ok(chunk),
            // The rows since the change was published were made by the model before it, so they go again with the new one.
            Ok(false) => {
                self.undo_chunk();
                Ok(Chunk { moved: true, ..Default::default() })
            }
            Err(refusal) => {
                self.undo_chunk();
                Err((chunk.took, refusal))
            }
        }
    }

    fn readable_type_of(&self, actor: &Actor, ty: &str) -> Result<(), Refusal> {
        if self.can_read_type(actor, ty) {
            return Ok(());
        }
        Err(refused("unknown_type", format!("There's no type `{ty}` that you can read."), "Give one of the types the import lists without a file."))
    }

    /// What the answer says of the file and the mapping, dry run or not.
    #[allow(clippy::too_many_arguments)]
    fn about_file(&self, table: &Table, name: &str, ty: &str, action_name: &str, action: &Action, mapping: &BTreeMap<String, String>, match_on: &[String], unmapped: &[String]) -> Value {
        let sample: Vec<Value> = table.rows.iter().take(5).map(|(line, cells)| json!({ "row": line, "cells": cells.iter().map(Cell::text).collect::<Vec<_>>() })).collect();
        json!({
            "file": file_of(table, name),
            "columns": table.headers,
            "sample": sample,
            "import": self.describe_import(ty, action_name, action),
            "mapping": mapping,
            "match_on": match_on,
            "unmapped": unmapped,
        })
    }

    /// Every record of a type the person may read, page by page through `query`, each page on the audit log.
    fn all_readable(&mut self, actor: &Actor, ty: &str, fields: &[String]) -> Result<Vec<Value>, Refusal> {
        let mut out = Vec::new();
        let mut offset = 0;
        loop {
            let page = self.call(actor, "query", &json!({ "type": ty, "fields": fields, "limit": PAGE, "offset": offset }));
            if let Some(code) = page["error"].as_str() {
                return Err(refused(code, page["message"].as_str().unwrap_or("It couldn't be read."), page["fix"].as_str().unwrap_or("Try again.")));
            }
            let total = page["total"].as_i64().unwrap_or(0);
            if total > MOST_COMPARED {
                return Err(refused(
                    "too_many_to_compare",
                    format!("There are more than {MOST_COMPARED} records of {ty} to compare the rows with."),
                    "Import without matching rows (`match_on` as []), or ask whoever runs Sepia to add them another way.",
                ));
            }
            let records = page["records"].as_array().cloned().unwrap_or_default();
            let got = records.len() as i64;
            out.extend(records);
            offset += got;
            if got < PAGE || offset >= total {
                return Ok(out);
            }
        }
    }

    /// The records of a type the person may read, by their title as it's compared.
    fn titles_of(&mut self, actor: &Actor, ty: &str) -> Result<HashMap<String, Vec<String>>, Refusal> {
        let title = self.compiled.ontology.object_types[ty].title.clone();
        let mut by = HashMap::<String, Vec<String>>::new();
        for record in self.all_readable(actor, ty, &[title])? {
            if record["title"].is_null() || record["title"].get("withheld").is_some() {
                continue;
            }
            if let Some(object) = record["object"].as_str() {
                by.entry(compared(&record["title"])).or_default().push(object.to_string());
            }
        }
        Ok(by)
    }

    /// The records of a type the person may read, by the values rows are matched on. One with any of them withheld or
    /// empty isn't matched.
    fn existing(&mut self, actor: &Actor, ty: &str, match_on: &[String]) -> Result<HashMap<String, String>, Refusal> {
        let mut by = HashMap::new();
        for record in self.all_readable(actor, ty, match_on)? {
            let values: Vec<&Value> = match_on.iter().map(|m| &record["fields"][m]).collect();
            if values.iter().any(|v| v.is_null() || v.get("withheld").is_some()) {
                continue;
            }
            let key = values.iter().map(|v| compared(v)).collect::<Vec<_>>().join("\u{1f}");
            if let Some(object) = record["object"].as_str() {
                by.entry(key).or_insert_with(|| object.to_string());
            }
        }
        Ok(by)
    }
}

/// The tools this answers, as the toolkit lists and runs them (see `crate::tools::Tool`).
pub(crate) const TOOLS: &[Tool] = &[
    Tool::run_by_call("import", Who::People, 100, import_definition),
];

fn import_definition() -> Value {
    json!({
        "name": "import",
        "description": "Imports records from a CSV or an XLSX into a type Sepia keeps itself, by running the type's own create action once for each row, as you, each on its own and on the audit log. Without a file, it lists the types you may import into, with each action's parameters. A file without `type` is planned, and nothing is made: each column's kind and examples, the types it fits (by the file's name, and by columns that mean the type's fields, in English or German), the one it goes `into` with the dry run into it as `checked` (its matching and counts), or, when none fits and you look after the model, a new type drafted from it as `draft`. With `draft` true, it drafts a new type from the file, if you look after the model. With a file and a type, it's a dry run unless `dry_run` is false: it says what each row would become (new, a duplicate of a record you can read, a repeat of a row above, or a problem and why) without making anything. Columns fill parameters by what they mean unless `columns` maps them; `not_taken` lists fields the file fills that the create action doesn't take yet, `offered` the columns that fill nothing, and `values` how a list's values were read, null where one means none of the field's, which is left empty unless `values` gives one; rows are matched on the type's title unless `match_on` says otherwise, and [] matches nothing. A cell that names a record is looked up by its title among those you can read. What was read some other way than the file has it is said: under `file`, the rows above the headers (`header_row`), a total left out (`total_row`), characters nobody can see (`hidden`), quotes never closed (`quotes`) and rows past the most an import takes (`left_out`); and `nothing`, cells such as N/A left empty. Duplicates, repeats and problems are skipped; an action that needs approval leaves its rows waiting in Decisions.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "type": { "type": "string", "description": "The type to import into." },
                "action": { "type": "string", "description": "Its create action, if it has more than one." },
                "name": { "type": "string", "description": "The file's name, such as clients.xlsx." },
                "content_base64": { "type": "string", "description": "The file's bytes, at most 25 MB." },
                "sheet": { "type": "string", "description": "An XLSX's sheet. Defaults to its first." },
                "header_row": { "type": "integer", "description": "The row that names the columns, counted from 1 in the file, or 0 when none does and the first row is a record. Left out, it's found: `file.header_row` says which." },
                "encoding": { "type": "string", "description": "The encoding a CSV was saved in, such as windows-1251. Left out, it's worked out. When `file.encodings` lists more than one, it isn't certain, and importing needs it given." },
                "dates": { "type": "object", "description": "Which comes first in a column's dates, as {\"column\": \"day\"} or \"month\". Needed to import a column the answer's `dates` lists, whose dates could be read either way." },
                "columns": { "type": "object", "description": "Which column fills each parameter, as {\"parameter\": \"column\"}." },
                "match_on": { "type": "array", "items": { "type": "string" }, "description": "The parameters that make a row the same as a record already there." },
                "values": { "type": "object", "description": "What a list's values in the file mean, by parameter, as {\"stage\": {\"rückruf\": \"contacted\"}}; null leaves one empty." },
                "currency": { "type": "string", "description": "The currency of amounts written without one, such as EUR." },
                "dry_run": { "type": "boolean", "description": "Defaults to true. False makes the records." },
                "key": { "type": "string", "description": "Needed to import: a key of your own, so trying again makes nothing twice." },
                "draft": { "type": "boolean", "description": "Drafts a new type from the file instead, for someone who looks after the model." }
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r() -> Reading<'static> {
        Reading::default()
    }

    #[test]
    fn dates_are_read_as_people_write_them_and_an_unclear_one_is_said() {
        assert_eq!(parse_date("2026-07-01").unwrap(), "2026-07-01");
        assert_eq!(parse_date("1.7.2026").unwrap(), "2026-07-01");
        assert_eq!(parse_date("01.07.26").unwrap(), "2026-07-01");
        assert_eq!(parse_date("2026/07/01").unwrap(), "2026-07-01");
        assert_eq!(parse_date("31/12/2026").unwrap(), "2026-12-31");
        assert_eq!(parse_date("12/31/2026").unwrap(), "2026-12-31");
        assert!(parse_date("03/04/2026").unwrap_err().contains("could be"));
        assert!(parse_date("30.02.2026").is_err());
        assert!(parse_date("soon").is_err());
        assert_eq!(parse_date("2026-07-01T10:00:00Z").unwrap(), "2026-07-01");
    }

    #[test]
    fn dates_are_read_in_words_in_other_scripts_and_in_the_order_their_column_says() {
        for text in ["03 Nov 2026", "3. November 2026", "Nov 3, 2026", "3 de noviembre de 2026", "3 novembre 2026", "3 ноября 2026 г.", "2026年11月3日", "2026년 11월 3일", "٠٣/١١/٢٠٢٦", "０３．１１．２０２６", "3. 11. 2026", "3-Nov-26", "3rd November 2026"] {
            assert_eq!(read_date(text, Some(Order::Day)).as_deref(), Ok("2026-11-03"), "{text}");
        }
        assert_eq!(read_date("11/03/2026", Some(Order::Month)).unwrap(), "2026-11-03");
        assert_eq!(read_date("11/03/2026", Some(Order::Day)).unwrap(), "2026-03-11");
        assert_eq!(read_date("01.07.85", None).unwrap(), "1985-07-01");
        assert!(read_date("Monday 3", None).is_err() && read_date("Marta 3 2026 41", None).is_err());
        assert_eq!(dates_in(["11/03/2026", "11/14/2026"].into_iter()), Dates::Clear(Some(Order::Month)));
        assert_eq!(dates_in(["03/11/2026", "14/11/2026"].into_iter()), Dates::Clear(Some(Order::Day)));
        assert_eq!(dates_in(["2026-11-03", "03.11.2026", "04/04/2026"].into_iter()), Dates::Clear(None));
        assert_eq!(dates_in(["04/04/2026", "03/11/2026"].into_iter()), Dates::Either("03/11/2026".into()));
    }

    #[test]
    fn whats_written_for_nothing_is_empty_where_the_field_makes_it_clear() {
        for text in ["N/A", "n/a", "-", "—", "#N/A", "0000-00-00"] {
            assert!(is_nothing(text, "string", true) && is_nothing(text, "date", false), "{text}");
        }
        for text in ["NA", "null", "None", "NaN"] {
            assert!(is_nothing(text, "integer", false) && !is_nothing(text, "string", false), "{text}");
        }
        assert!(is_nothing("NULL", "string", false), "a database's");
        assert!(!is_nothing("NULL", "string", true) && !is_nothing("Null", "string", true), "a person's name");
        assert!(!is_nothing("0", "integer", false) && !is_nothing("-5", "integer", false));
        assert_eq!(value_of(&Cell::Text("n/a".into()), "money", &[], r()).unwrap(), None);
    }

    #[test]
    fn a_last_row_is_a_total_only_when_it_adds_up_or_holds_nothing_else() {
        for (csv, total) in [
            ("Name,City,Amount\nAnn,Oslo,10\nBo,Rome,5\nTotal,,15\n", Some(4)),
            ("Name,Amount\nAnn,10\nBo,5\nTotal,15\n", Some(4)),
            ("Name;Ort;Betrag\nAnn;Ulm;1.000,50\nBo;Bonn;2,00\n\nGesamt:;;1.002,50 €\n", Some(5)),
            ("Имя;Город;Сумма\nИван;Омск;10\nОльга;Тверь;5\nИтого;;15\n", Some(4)),
            ("Name,City,Amount\nAnn,Oslo,10\nBo,Rome,5\nTotal: 2,,\n", Some(4)),
            ("Name,Employees\nShell,10\nTotal,7\n", None),
            ("Name,City,Employees\nShell,London,10\nTotal,Paris,10\n", None),
        ] {
            let mut table = sheets::read("a.csv", csv.as_bytes(), &How::default()).unwrap();
            let rows = table.rows.len();
            let reading = reading_of(&table, &Value::Null);
            leave_out_total(&mut table, reading);
            assert_eq!(table.total_row, total, "{csv}");
            assert_eq!(table.rows.len(), rows - usize::from(total.is_some()));
        }
    }

    #[test]
    fn a_file_says_which_mark_its_numbers_use() {
        let comma = |csv: &str| reading_of(&sheets::read("a.csv", csv.as_bytes(), &How::default()).unwrap(), &Value::Null).decimal_comma;
        assert!(comma("Name;Price\nAnn;1.500\n"), "split by semicolons, as Excel saves it where a comma is the decimal mark");
        assert!(!comma("Name;Price\nAnn;1.50\nBo;1,500.25\n"));
        assert!(comma("Name\tPrice\nAnn\t1,50\nBo\t1.500\n"));
        assert!(!comma("Name,Price\nAnn,1500\n"));
    }

    #[test]
    fn excel_keeps_dates_as_numbers_counted_from_1900_or_1904() {
        assert_eq!(value_of(&Cell::Number(46204.0), "date", &[], r()).unwrap(), Some(json!("2026-07-01")));
        assert_eq!(value_of(&Cell::Number(1.0), "date", &[], r()).unwrap(), Some(json!("1900-01-01")));
        assert_eq!(value_of(&Cell::Number(61.0), "date", &[], r()).unwrap(), Some(json!("1900-03-01")));
        let mac = Reading { from_1904: true, ..r() };
        assert_eq!(value_of(&Cell::Number(44742.0), "date", &[], mac).unwrap(), Some(json!("2026-07-01")));
        assert_eq!(value_of(&Cell::Number(46204.5), "timestamp", &[], r()).unwrap(), Some(json!("2026-07-01T12:00:00Z")));
    }

    #[test]
    fn numbers_take_either_decimal_mark() {
        assert_eq!(parse_number("1234.5", false), Some(1234.5));
        assert_eq!(parse_number("1,234.50", false), Some(1234.5));
        assert_eq!(parse_number("1.234,50", false), Some(1234.5));
        assert_eq!(parse_number("1 234,5", false), Some(1234.5));
        assert_eq!(parse_number("12,5", false), Some(12.5));
        assert_eq!(parse_number("1,500", false), Some(1500.0));
        assert_eq!(parse_number("1,500", true), Some(1.5));
        assert_eq!(parse_number("1.500", true), Some(1500.0));
        assert_eq!(parse_number("-3", false), Some(-3.0));
        assert_eq!(parse_number("twelve", false), None);
    }

    #[test]
    fn money_takes_its_currency_from_the_cell_or_the_column() {
        let euros = Reading { decimal_comma: true, ..r() };
        assert_eq!(value_of(&Cell::Text("1.200,00 EUR".into()), "money", &[], euros).unwrap(), Some(json!({ "amount": 1200, "currency": "EUR" })));
        assert_eq!(value_of(&Cell::Text("€ 99,50".into()), "money", &[], euros).unwrap(), Some(json!({ "amount": 99.5, "currency": "EUR" })));
        assert_eq!(value_of(&Cell::Text("usd 10".into()), "money", &[], r()).unwrap(), Some(json!({ "amount": 10, "currency": "USD" })));
        for (text, currency) in [("1.200 ₺", "TRY"), ("1 200 ₽", "RUB"), ("1200 руб.", "RUB"), ("R$ 1.200,00", "BRL"), ("1 200,00 zł", "PLN"), ("￥1200", "JPY")] {
            assert_eq!(value_of(&Cell::Text(text.into()), "money", &[], euros).unwrap(), Some(json!({ "amount": 1200, "currency": currency })), "{text}");
        }
        assert_eq!(value_of(&Cell::Text("¥12".into()), "money", &[], Reading { yuan: true, ..r() }).unwrap(), Some(json!({ "amount": 12, "currency": "CNY" })));
        assert_eq!(value_of(&Cell::Text("$12".into()), "money", &[], Reading { currency: Some("CAD"), ..r() }).unwrap(), Some(json!({ "amount": 12, "currency": "CAD" })));
        assert!(value_of(&Cell::Number(10.0), "money", &[], r()).unwrap_err().contains("no currency"));
        let given = Reading { currency: Some("chf"), ..r() };
        assert_eq!(value_of(&Cell::Number(10.0), "money", &[], given).unwrap(), Some(json!({ "amount": 10, "currency": "CHF" })));
    }

    #[test]
    fn yes_or_no_a_list_value_and_whole_numbers_are_checked() {
        assert_eq!(value_of(&Cell::Text("Ja".into()), "boolean", &[], r()).unwrap(), Some(json!(true)));
        assert_eq!(value_of(&Cell::Bool(false), "boolean", &[], r()).unwrap(), Some(json!(false)));
        assert!(value_of(&Cell::Text("maybe".into()), "boolean", &[], r()).is_err());
        let values = vec!["on_hold".to_string(), "open".to_string()];
        assert_eq!(value_of(&Cell::Text("On hold".into()), "enum", &values, r()).unwrap(), Some(json!("on_hold")));
        assert!(value_of(&Cell::Text("closed".into()), "enum", &values, r()).unwrap_err().contains("on_hold, open"));
        assert_eq!(value_of(&Cell::Text("12".into()), "integer", &[], r()).unwrap(), Some(json!(12)));
        assert!(value_of(&Cell::Text("12.5".into()), "integer", &[], r()).is_err());
        assert_eq!(value_of(&Cell::Number(1067.0), "string", &[], r()).unwrap(), Some(json!("1067")));
        assert_eq!(value_of(&Cell::Text("  ".into()), "string", &[], r()).unwrap(), None);
    }

    #[test]
    fn times_are_checked_before_they_reach_the_store() {
        assert_eq!(parse_time("2026-07-01", None).unwrap(), "2026-07-01T00:00:00Z");
        assert_eq!(parse_time("2026-07-01 09:30", None).unwrap(), "2026-07-01T09:30:00Z");
        assert_eq!(parse_time("2026-07-01T09:30:15+02:00", None).unwrap(), "2026-07-01T09:30:15+02:00");
        assert_eq!(parse_time("3 Nov 2026, 2:05 PM", None).unwrap(), "2026-11-03T14:05:00Z");
        assert_eq!(parse_time("03.11.2026 9:30", None).unwrap(), "2026-11-03T09:30:00Z");
        assert!(parse_time("2026-07-01T25:00", None).is_err());
        assert!(parse_time("2026-07-01T09:30'; drop", None).is_err());
    }
}
