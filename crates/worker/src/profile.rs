//! The profiler: what's in a source, worked out on this machine. Statistics and shapes describe the data without
//! quoting it. Values quote it, so they're kept apart, in `top_values`, `samples`, `lowest` and `highest`, and only
//! reach a model that's cleared for them. A column that looks sensitive keeps none of them, and no shapes either.

use crate::source::Connectors;
use duckdb::Connection;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, HashSet};
use std::path::Path;

/// About how many rows of each table it reads. A table that holds more is read from all over, so a code only this year's
/// rows have is found.
const SAMPLE_ROWS: u64 = 20_000;

/// A column with this few values gets them all listed, because it's probably a code with a meaning.
const FEW_VALUES: i64 = 30;

/// How many tables are worked out at a time, at most half as many as the machine has cores.
const MOST_AT_ONCE: usize = 4;

/// How much of a column has to be found in another table's key for it to look like a link.
const LINK_OVERLAP: f64 = 0.95;

/// A column needs this many different values to be judged, or a status code would look like a link to anything. With
/// fewer, only a key of the same name that holds them all does.
const LEAST_VALUES_FOR_A_LINK: usize = 5;

const MOST_VALUES_TO_LOOK_UP: u64 = 200;

/// How many of a column's values are looked up first in a table that was only partly read, and how many of those it has
/// to hold for the rest to be.
const FIRST_LOOKED_UP: usize = 5;
const FIRST_FOUND: usize = 4;

/// A column of whole numbers that reaches less than this share of a key's range is a count of something, not a link: an
/// order line's quantity is always found among a long list of numbers from one.
const LEAST_REACH: f64 = 0.05;

/// A table with no unique column often has a pair that's unique, and this many columns are tried for one.
const COLUMNS_TRIED_AS_PAIRS: usize = 8;

/// Parts of a column's name that say it holds personal or financial data. Passport and ID numbers and people's names
/// are here because a maritime sample's crew list (`pp_no`, `vorname`) went to a model unmarked.
const SENSITIVE_NAMES: &[&str] = &[
    "mail", "eml", "phone", "telef", "tel_", "fax", "mobil", "iban", "bic", "konto", "bank", "ssn", "svnr", "steuer", "tax_id", "taxid", "ust_id", "vat", "salary", "gehalt", "geh_", "lohn", "wage", "passw", "pwd",
    "secret", "token", "birth", "dob", "gebdat", "geburt", "credit", "cvv", "passport", "pp_no", "passnr", "pass_nr", "ausweis", "id_card", "idcard",
    "national_id", "nationalid", "fuehrerschein", "license_no", "licence_no", "first_name", "last_name", "firstname", "lastname", "vorname", "nachname",
    "surname",
];

const VALUE_PATTERNS: [(&str, &str); 4] = [
    ("email addresses", r"[^@\s]+@[^@\s]+\.[^@\s]+"),
    ("bank account numbers", r"[A-Z]{2}[0-9]{2}[A-Z0-9]{10,30}"),
    ("card numbers", r"[0-9]{4}[ -]?[0-9]{4}[ -]?[0-9]{4}[ -]?[0-9]{1,7}"),
    // With 00 for the +, a country's code and at least seven more digits. A customer's number with zeros in front, such
    // as 0000100023, isn't one.
    ("phone numbers", r"(\+[0-9][0-9 ()/-]{7,18}|00[1-9][0-9 ()/-]{8,18})"),
];

fn quote(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

fn text(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}

fn is_string_type(ty: &str) -> bool {
    let ty = ty.to_uppercase();
    ty.contains("VARCHAR") || ty.contains("CHAR") || ty.contains("TEXT")
}

fn strings(db: &Connection, sql: &str) -> Result<Vec<Vec<Option<String>>>, duckdb::Error> {
    let mut statement = db.prepare(sql)?;
    let mut rows = statement.query([])?;
    let mut out = Vec::new();
    while let Some(row) = rows.next()? {
        let mut values = Vec::new();
        let mut i = 0;
        while let Ok(value) = row.get::<_, Option<String>>(i) {
            values.push(value);
            i += 1;
        }
        out.push(values);
    }
    Ok(out)
}

/// Why a column looks sensitive, if it does, from its name and from how much of it is written like each of
/// `VALUE_PATTERNS`.
fn looks_sensitive(name: &str, like: &[f64]) -> Option<String> {
    if let Some(i) = like.iter().position(|share| *share > 0.5) {
        return Some(format!("Its values look like {}.", VALUE_PATTERNS[i].0));
    }
    let lower = name.to_lowercase();
    SENSITIVE_NAMES.iter().find(|hint| lower.contains(*hint)).map(|hint| format!("Its name contains `{hint}`."))
}

/// The commonest shapes among a column's values and how many rows each has: `GL-0123` and `20260401` say what they are
/// without saying what they hold.
fn shapes(values: &[Counted], rows: i64) -> Value {
    let mut counts: BTreeMap<String, i64> = BTreeMap::new();
    for v in values {
        let shape = if v.value.chars().nth(24).is_some() { "long text".to_string() } else { shape(&v.value) };
        *counts.entry(shape).or_default() += v.count;
    }
    let mut counts: Vec<(String, i64)> = counts.into_iter().collect();
    counts.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
    counts.iter().take(4).map(|(shape, count)| json!({ "shape": shape, "share": share_of(*count, rows) })).collect()
}

fn share_of(count: i64, rows: i64) -> f64 {
    (count as f64 / rows.max(1) as f64 * 100.0).round() / 100.0
}

/// A value's shape. Digits become 9 and letters A, in any script, and anything else that isn't plain punctuation becomes
/// `?`, so a name in Cyrillic or with an umlaut says no more than one in ASCII.
pub fn shape(value: &str) -> String {
    value
        .chars()
        .take(24)
        .map(|c| if c.is_numeric() { '9' } else if c.is_alphabetic() { 'A' } else if c == ' ' || c.is_ascii_punctuation() { c } else { '?' })
        .collect()
}

/// A value's shape in place of the value, wherever one is quoted, because this goes to a model. It says enough to fix a
/// date read the wrong way, and holds nothing from the source. An apostrophe inside a word isn't a quote.
pub fn shape_quoted(text: &str) -> String {
    // What a row's reason says is known, so a value with quotes of its own can't end its quote early.
    for ending in ["' doesn't fit a ", "' isn't an allowed value."] {
        if let (Some(start), Some(end)) = (text.find('\''), text.rfind(ending))
            && start < end
        {
            return format!("{}{}{}", &text[..=start], shape(&text[start + 1..end]), &text[end..]);
        }
    }
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::new();
    let mut quoted: Option<String> = None;
    for (i, c) in chars.iter().enumerate() {
        let before = i.checked_sub(1).and_then(|at| chars.get(at)).is_some_and(|p| p.is_alphanumeric());
        let after = chars.get(i + 1).is_some_and(|n| n.is_alphanumeric());
        match &mut quoted {
            Some(inside) if *c == '\'' && !after => {
                out.push_str(&shape(inside));
                out.push(*c);
                quoted = None;
            }
            Some(inside) => inside.push(*c),
            None if *c == '\'' && !before => {
                out.push(*c);
                quoted = Some(String::new());
            }
            None => out.push(*c),
        }
    }
    if let Some(inside) = quoted {
        out.push_str(&shape(&inside));
    }
    out
}

/// What a database said, fit for a model. An error about names or syntax comes from the draft and the schema, and it's
/// what the agent needs to fix its SQL, so it stays. Any other can quote a row, in quotes of any kind, so only its kind
/// goes.
pub fn for_a_model(message: &str) -> String {
    const ABOUT_NAMES: [&str; 3] = ["Parser Error:", "Binder Error:", "Catalog Error:"];
    if ABOUT_NAMES.iter().any(|kind| message.contains(kind)) {
        return shape_quoted(message);
    }
    let said = message.split(": ").next().unwrap_or(message);
    // The lockdown says this, and it's about where a binding reached, not what a row holds.
    if message.contains("Permission Error:") {
        return format!("{said}: Permission Error. A binding can only read the source's tables, and nothing else on this machine.");
    }
    let kind = message
        .find(" Error:")
        .map(|end| {
            let before = &message[..end];
            format!("{} Error", &before[before.rfind(": ").map_or(0, |at| at + 2)..])
        })
        .unwrap_or_else(|| "an error".to_string());
    format!(
        "{said}: {kind}, on a value. What the database said isn't shown, because it can quote a row. Where one row's value can fail, a TRY_CAST or try_strptime sends that row to quarantine instead, and try_draft counts it."
    )
}

/// A column's values only help find links if they could be a key: whole numbers or text, not amounts or times.
fn could_be_a_key(ty: &str) -> bool {
    let ty = ty.to_uppercase();
    is_string_type(&ty) || (ty.contains("INT") && !ty.contains("INTERVAL"))
}

/// Whether a column holds decimals, which many order systems keep their whole numbers as.
fn is_decimal(ty: &str) -> bool {
    let ty = ty.to_uppercase();
    ty.starts_with("DECIMAL") || ty == "DOUBLE" || ty == "FLOAT"
}

/// A column as DuckDB reads it, and what's asked about it along with every other column of its table.
struct Column {
    name: String,
    ty: String,
}

/// What one question about a whole table says of one column.
struct Told {
    nulls: i64,
    distinct: i64,
    lowest: Option<String>,
    highest: Option<String>,
    not_whole: i64,
    like: Vec<f64>,
}

const TOLD: usize = 5 + VALUE_PATTERNS.len();

/// How many rows the table has, and what's true of each column, asked in one go: a wide system has thousands of
/// columns, and each question costs the same few milliseconds however little it asks.
fn tell(db: &Connection, from: &str, columns: &[Column]) -> Result<(i64, Vec<Told>), duckdb::Error> {
    let mut asked = vec!["count(*)::VARCHAR".to_string()];
    for Column { name, ty } in columns {
        let column = quote(name);
        let is_string = is_string_type(ty);
        let bound = if is_string { format!("length({column})") } else { column.clone() };
        asked.extend([
            format!("count(*) FILTER (WHERE {column} IS NULL)::VARCHAR"),
            format!("count(DISTINCT {column})::VARCHAR"),
            format!("min({bound})::VARCHAR"),
            format!("max({bound})::VARCHAR"),
            if is_decimal(ty) { format!("count(*) FILTER (WHERE {column} <> trunc({column}) OR abs({column}) >= 1e18)::VARCHAR") } else { "'0'".to_string() },
        ]);
        asked.extend(VALUE_PATTERNS.iter().map(|(_, pattern)| if is_string { format!("avg(CASE regexp_full_match({column}, {}) WHEN true THEN 1.0 WHEN false THEN 0.0 END)::VARCHAR", text(pattern)) } else { "NULL::VARCHAR".to_string() }));
    }
    let row = strings(db, &format!("SELECT {} FROM {from}", asked.join(", ")))?.remove(0);
    let whole = |v: &Option<String>| v.as_deref().and_then(|v| v.parse().ok()).unwrap_or(0);
    let told = row[1..]
        .chunks(TOLD)
        .map(|t| Told { nulls: whole(&t[0]), distinct: whole(&t[1]), lowest: t[2].clone(), highest: t[3].clone(), not_whole: whole(&t[4]), like: t[5..].iter().map(|v| v.as_deref().and_then(|v| v.parse().ok()).unwrap_or(0.0)).collect() })
        .collect();
    Ok((whole(&row[0]), told))
}

/// One of a column's different values, as text, with how many rows hold it.
struct Counted {
    value: String,
    count: i64,
    /// The value as a key would write it, and where it falls when they're put in no particular order.
    key: String,
    order: u64,
}

fn counted(db: &Connection, from: &str, column: &str, written: &str) -> Result<Vec<Counted>, duckdb::Error> {
    let sql = format!(
        "SELECT v, n::VARCHAR, w, hash(w)::VARCHAR
         FROM (SELECT CAST({column} AS VARCHAR) AS v, CAST({written} AS VARCHAR) AS w, count(*) AS n FROM {from} WHERE {column} IS NOT NULL GROUP BY 1, 2)"
    );
    let text = |v: Option<String>| v.unwrap_or_default();
    Ok(strings(db, &sql)?
        .into_iter()
        .map(|row| {
            let [value, count, key, order] = <[Option<String>; 4]>::try_from(row).unwrap_or_default();
            Counted { value: text(value), count: text(count).parse().unwrap_or(0), key: text(key), order: text(order).parse().unwrap_or(0) }
        })
        .collect())
}

/// One column's statistics, and its values kept apart.
fn profile_column(db: &Connection, from: &str, column: &Column, told: &Told, declared: &str, nullable: bool, rows: i64) -> Result<(Value, Vec<String>), duckdb::Error> {
    let Column { name, ty } = column;
    let unique = rows > 0 && told.nulls == 0 && told.distinct == rows;
    let mut out = json!({
        "name": name,
        "type": declared,
        "nullable": nullable,
        "empty_share": share_of(told.nulls, rows),
        "different_values": told.distinct,
        "unique": unique,
    });
    if let Some(why) = looks_sensitive(name, &told.like) {
        // Not even a shape, because an address's shape still says how long each part of it is.
        out["sensitive"] = json!(why);
        return Ok((out, Vec::new()));
    }
    if is_string_type(ty) {
        let length = |v: &Option<String>| v.as_deref().and_then(|v| v.parse::<i64>().ok());
        out["length"] = json!([length(&told.lowest), length(&told.highest)]);
    } else {
        out["lowest"] = json!(told.lowest);
        out["highest"] = json!(told.highest);
    }
    let quoted = quote(name);
    let whole_decimals = is_decimal(ty) && told.not_whole == 0;
    let written = if whole_decimals { format!("CAST({quoted} AS HUGEINT)") } else { quoted.clone() };
    let mut values = if told.nulls == rows { Vec::new() } else { counted(db, from, &quoted, &written)? };
    out["shapes"] = shapes(&values, rows);
    values.sort_by(|a, b| a.value.cmp(&b.value));
    if told.distinct <= FEW_VALUES {
        let mut top: Vec<&Counted> = values.iter().collect();
        top.sort_by_key(|v| std::cmp::Reverse(v.count));
        out["top_values"] = top.iter().map(|v| json!({ "value": v.value, "count": v.count })).collect();
    } else {
        out["samples"] = values.iter().take(3).map(|v| json!(v.value)).collect();
    }
    if !could_be_a_key(ty) && !whole_decimals {
        return Ok((out, Vec::new()));
    }
    // A key is kept whole, and a column to look up in the keys only needs enough to judge it, from all over.
    values.sort_by_key(|v| v.order);
    let most = if unique { usize::MAX } else { MOST_VALUES_TO_LOOK_UP as usize };
    Ok((out, values.into_iter().take(most).map(|v| v.key).collect()))
}

/// One table's profile, and each column's values for looking for links.
fn profile_table(db: &Connection, source: &str, entity: &Value, label: &str) -> Profiled {
    let file = entity["file"].as_str().unwrap_or_default().replace('\\', "/");
    // Read into memory once, since each column is asked about.
    db.execute_batch(&format!("CREATE OR REPLACE TEMP TABLE sampled AS SELECT * FROM read_parquet({})", text(&file))).map_err(|e| e.to_string())?;
    let from = "sampled";
    let read: Vec<Column> = strings(db, &format!("SELECT column_name, column_type FROM (DESCRIBE {from})"))
        .map_err(|e| e.to_string())?
        .into_iter()
        .map(|mut row| Column { ty: row.pop().flatten().unwrap_or_default(), name: row.pop().flatten().unwrap_or_default() })
        .collect();
    let (rows, told) = tell(db, from, &read).map_err(|e| e.to_string())?;
    let declared: BTreeMap<&str, (&str, bool)> = entity["columns"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|c| (c["name"].as_str().unwrap_or_default(), (c["type"].as_str().unwrap_or_default(), c["nullable"].as_bool().unwrap_or(true))))
        .collect();
    let mut columns = Vec::new();
    let mut held = Vec::new();
    for (column, told) in read.iter().zip(&told) {
        let (declared_type, nullable) = declared.get(column.name.as_str()).copied().unwrap_or((&column.ty, true));
        let (profiled, values) = profile_column(db, from, column, told, declared_type, nullable, rows).map_err(|e| format!("`{}`: {e}", column.name))?;
        columns.push(profiled);
        held.push(values);
    }
    let mut unique_pairs = Vec::new();
    if rows > 0 && !columns.iter().any(|c| c["unique"] == true) {
        let names: Vec<&str> = columns.iter().filter(|c| c["empty_share"] == 0.0).filter_map(|c| c["name"].as_str()).take(COLUMNS_TRIED_AS_PAIRS).collect();
        let pairs: Vec<(&str, &str)> = names.iter().enumerate().flat_map(|(i, a)| names[i + 1..].iter().map(move |b| (*a, *b))).collect();
        if !pairs.is_empty() {
            let asked: Vec<String> = pairs.iter().map(|(a, b)| format!("count(DISTINCT ({}, {}))::VARCHAR", quote(a), quote(b))).collect();
            let found = strings(db, &format!("SELECT {} FROM {from}", asked.join(", "))).map_err(|e| e.to_string())?;
            let rows = rows.to_string();
            unique_pairs = pairs.iter().zip(&found[0]).filter(|(_, n)| n.as_deref() == Some(&rows)).map(|((a, b), _)| json!([a, b])).collect();
        }
    }
    let table = json!({
        "table": label,
        "source": source,
        "file": file,
        "rows": entity["total"].as_i64().unwrap_or(rows),
        "read": rows,
        "declared_keys": entity["keys"],
        "declared_links": entity["foreign_keys"],
        "unique_pairs": unique_pairs,
        "columns": columns,
    });
    Ok((table, held))
}

/// How much of these values are among a key's, where it's at least this much. Most columns have nothing to do with most
/// keys, so it stops at the first values that settle it.
fn share_in(members: &HashSet<String>, values: &[String], least: f64) -> Option<f64> {
    let mut missing = 0;
    for value in values {
        if !members.contains(value) {
            missing += 1;
            if ((values.len() - missing) as f64) / (values.len() as f64) < least {
                return None;
            }
        }
    }
    Some((values.len() - missing) as f64 / values.len() as f64)
}

/// A table's profile with each column's values, or why it couldn't be worked out.
type Profiled = Result<(Value, Vec<Vec<String>>), String>;

/// Every table's profile, in their order. A few are worked out at a time, each with a database of its own that uses one
/// thread: they're small, and DuckDB sharing one out among threads takes longer than reading it.
fn profile_tables(read: &[(&str, String, &Value)]) -> Result<Vec<Profiled>, String> {
    let at_once = std::thread::available_parallelism().map_or(1, |n| n.get() / 2).clamp(1, MOST_AT_ONCE);
    let next = std::sync::atomic::AtomicUsize::new(0);
    let mut done = std::thread::scope(|scope| {
        let working: Vec<_> = (0..at_once.min(read.len()))
            .map(|_| {
                scope.spawn(|| {
                    let db = Connection::open_in_memory().and_then(|db| db.execute_batch("SET threads = 1").map(|()| db)).map_err(|e| e.to_string())?;
                    let mut done = Vec::new();
                    loop {
                        let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let Some((source, label, entity)) = read.get(i) else { return Ok(done) };
                        done.push((i, profile_table(&db, source, entity, label)));
                    }
                })
            })
            .collect();
        let mut all = Vec::new();
        for worker in working {
            all.extend(worker.join().unwrap_or_else(|_| Err("Working out a table stopped unexpectedly.".to_string()))?);
        }
        Ok::<Vec<(usize, Profiled)>, String>(all)
    })?;
    done.sort_by_key(|(i, _)| *i);
    Ok(done.into_iter().map(|(_, profiled)| profiled).collect())
}

/// A value the way links are compared by when the values themselves don't match: without spaces around it, and a number
/// without the zeros in front, which one system keeps and another doesn't.
fn as_a_key(value: &str) -> String {
    let value = value.trim();
    if value.len() > 1 && value.bytes().all(|b| b.is_ascii_digit()) {
        let short = value.trim_start_matches('0');
        return if short.is_empty() { "0" } else { short }.to_string();
    }
    value.to_string()
}

/// A column's whole numbers, for telling a link from a count.
struct Numbers {
    highest: f64,
    /// Whether it numbers its own table's rows from one, as an `id` does.
    counts_up: bool,
}

impl Numbers {
    fn of(column: &Value, values: &[String]) -> Option<Numbers> {
        let read: Vec<i64> = values.iter().map(|v| as_a_key(v).parse().ok()).collect::<Option<_>>()?;
        let told = |key: &str| column[key].as_str().and_then(|v| v.parse::<f64>().ok());
        let highest = told("highest").unwrap_or_else(|| read.iter().copied().max().unwrap_or(0) as f64);
        let lowest = told("lowest").unwrap_or_else(|| read.iter().copied().min().unwrap_or(0) as f64);
        let different = column["different_values"].as_f64().unwrap_or(0.0);
        Some(Numbers { highest, counts_up: column["unique"] == true && (0.0..=1.0).contains(&lowest) && highest <= different * 1.05 + 1.0 })
    }
}

/// A unique column, which another column's values may be from.
struct Key {
    table: usize,
    column: usize,
    /// How many rows its table holds, read or not.
    rows: usize,
    partly_read: bool,
    members: HashSet<String>,
    /// The same, as `as_a_key` writes them.
    alike: HashSet<String>,
    numbers: Option<Numbers>,
    /// How long each value is, when they're all digits and all as long: a number with zeros in front.
    padded: Option<usize>,
    shapes: HashSet<String>,
}

impl Key {
    fn new(table: usize, column: usize, values: &[String], of: &Value) -> Key {
        let read = of["read"].as_u64().unwrap_or(0);
        let rows = of["rows"].as_u64().unwrap_or(read);
        let digits = values.iter().all(|v| !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()));
        let first = values.first().map_or(0, String::len);
        Key {
            table,
            column,
            rows: rows.max(read) as usize,
            partly_read: rows > read,
            members: values.iter().cloned().collect(),
            alike: values.iter().map(|v| as_a_key(v)).collect(),
            numbers: Numbers::of(&of["columns"][column], values),
            padded: (digits && first > 1 && values.iter().all(|v| v.len() == first)).then_some(first),
            shapes: values.iter().take(1000).map(|v| shape(v.trim())).collect(),
        }
    }

    /// A value as this column would write it.
    fn write(&self, value: &str) -> String {
        match self.padded {
            Some(long) if as_a_key(value).bytes().all(|b| b.is_ascii_digit()) => format!("{:0>long$}", as_a_key(value)),
            _ if self.numbers.is_some() => as_a_key(value),
            _ => value.to_string(),
        }
    }
}

/// Most of what links to a large table links to rows a sample of it left out. So for each key of a table that was only
/// partly read, the values of the columns that could be from it are looked up in the source: a few of each, and the rest
/// where those are there. Only in the system the values came from.
fn look_up(connectors: &Connectors, sources: &[(String, String)], tables: &[Value], held: &[(usize, usize, Vec<String>)], keys: &mut BTreeMap<String, Key>) {
    for (source, connector) in sources {
        let large: Vec<String> = keys.iter().filter(|(_, k)| k.partly_read && tables[k.table]["source"] == source.as_str()).map(|(label, _)| label.clone()).collect();
        // Which columns' values to look up in each key, by their place in `held`.
        let mut may: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        for label in &large {
            let key = &keys[label];
            let some: Vec<usize> = held
                .iter()
                .enumerate()
                .filter(|(_, (t, c, values))| {
                    tables[*t]["source"] == source.as_str()
                        && (*t, *c) != (key.table, key.column)
                        && values.len() >= LEAST_VALUES_FOR_A_LINK
                        && if key.numbers.is_some() { as_a_key(&values[0]).bytes().all(|b| b.is_ascii_digit()) } else { key.shapes.contains(&shape(values[0].trim())) }
                })
                .map(|(i, _)| i)
                .collect();
            may.insert(label.clone(), some);
        }
        for round in 0..2 {
            let asks: Vec<(String, Vec<String>)> = may
                .iter()
                .filter_map(|(label, columns)| {
                    let key = &keys[label];
                    let wanted: std::collections::BTreeSet<String> = columns
                        .iter()
                        .flat_map(|i| held[*i].2.iter().take(if round == 0 { FIRST_LOOKED_UP } else { usize::MAX }))
                        .map(|v| key.write(v))
                        .filter(|v| !key.members.contains(v))
                        .collect();
                    (!wanted.is_empty()).then(|| (label.clone(), wanted.into_iter().collect()))
                })
                .collect();
            if asks.is_empty() {
                break;
            }
            let given: Vec<Value> = asks
                .iter()
                .map(|(label, values)| {
                    let key = &keys[label];
                    let (table, column) = (&tables[key.table], &tables[key.table]["columns"][key.column]["name"]);
                    let whole = table["table"].as_str().unwrap_or_default().strip_prefix(&format!("{source}.")).unwrap_or_default();
                    let (schema, name) = whole.split_once('.').unwrap_or(("", whole));
                    json!({ "schema": schema, "name": name, "column": column, "values": values })
                })
                .collect();
            // What can't be looked up leaves the links the samples show.
            let Ok(answer) = connectors.holds(source, connector, &json!(given)) else { return };
            for ((label, _), found) in asks.iter().zip(answer["found"].as_array().into_iter().flatten()) {
                let Some(key) = keys.get_mut(label) else { continue };
                for value in found.as_array().into_iter().flatten().filter_map(Value::as_str) {
                    key.alike.insert(as_a_key(value));
                    key.members.insert(value.to_string());
                }
            }
            for (label, columns) in &mut may {
                let key = &keys[label];
                columns.retain(|i| {
                    let first = held[*i].2.iter().take(FIRST_LOOKED_UP);
                    first.filter(|v| key.alike.contains(&as_a_key(v))).count() >= FIRST_FOUND
                });
            }
        }
    }
}

/// A table's columns by name, for telling a copy of another.
fn columns_of(table: &Value) -> Vec<String> {
    table["columns"].as_array().into_iter().flatten().filter_map(|c| c["name"].as_str()).map(str::to_lowercase).collect()
}

/// Says of each table what tells the few that matter from the rest: how many other tables link to it, and whether it has
/// the same columns as a fuller one, as a copy, last year's part or another log does.
fn arrange(tables: &mut [Value]) {
    let mut from: BTreeMap<String, HashSet<usize>> = BTreeMap::new();
    let mut alike: BTreeMap<(String, Vec<String>), Vec<usize>> = BTreeMap::new();
    for (i, table) in tables.iter().enumerate() {
        let columns: Vec<&Value> = table["columns"].as_array().into_iter().flatten().collect();
        for to in columns.iter().filter_map(|c| c["looks_like_link_to"][0]["to"].as_str()) {
            let to = to.rsplit_once('.').map_or(to, |(table, _)| table);
            if table["table"] != to {
                from.entry(to.to_string()).or_default().insert(i);
            }
        }
        alike.entry((table["source"].as_str().unwrap_or_default().to_string(), columns_of(table))).or_default().push(i);
    }
    for (_, mut group) in alike.into_iter().filter(|(_, g)| g.len() > 1) {
        // The fullest speaks for the rest.
        group.sort_by_key(|i| std::cmp::Reverse((tables[*i]["rows"].as_i64().unwrap_or(0), std::cmp::Reverse(*i))));
        let first = tables[group[0]]["table"].clone();
        for i in &group[1..] {
            tables[*i]["same_columns_as"] = first.clone();
        }
    }
    for table in tables.iter_mut() {
        let linked = from.get(table["table"].as_str().unwrap_or_default()).map_or(0, HashSet::len);
        table["linked_from"] = json!(linked);
    }
}

/// Up to `most` tables from `offset` on, for a model to choose from. With a `filter`, those whose names hold it. Without,
/// the ones others link to come first and then the fullest, tables with the same columns count as one, and empty ones
/// are only counted.
pub fn list(tables: &[Value], filter: &str, offset: usize, most: usize) -> Value {
    let rows = |t: &Value| t["rows"].as_i64().unwrap_or(0);
    let mut shown: Vec<&Value> = tables.iter().filter(|t| t["table"].as_str().unwrap_or_default().to_lowercase().contains(&filter.to_lowercase())).collect();
    let matching = shown.len();
    let mut out = json!({});
    if filter.is_empty() {
        shown.retain(|t| rows(t) > 0 && t.get("same_columns_as").is_none());
        out["empty_left_out"] = json!(tables.iter().filter(|t| rows(t) == 0).count());
    }
    shown.sort_by_key(|t| std::cmp::Reverse((t["linked_from"].as_u64().unwrap_or(0), rows(t))));
    let page: Vec<Value> = shown
        .iter()
        .skip(offset)
        .take(most)
        .map(|t| {
            let mut brief = in_brief(t);
            let like: Vec<&Value> = tables.iter().filter(|o| o["same_columns_as"] == t["table"] && rows(o) > 0).map(|o| &o["table"]).collect();
            if !like.is_empty() {
                brief["others_with_the_same_columns"] = json!({ "count": like.len(), "such_as": like.iter().take(3).collect::<Vec<_>>() });
            }
            brief
        })
        .collect();
    out["total"] = json!(matching);
    out["listed"] = json!(shown.len());
    out["tables"] = json!(page);
    out["more"] = json!(shown.len() > offset + most);
    out
}

/// Reads each source's tables and works out what's in them. Nothing leaves this machine, and a table that can't be
/// worked out is reported without stopping the rest.
pub fn profile(connectors: &Connectors, sources: &[(String, String)], only: &std::collections::HashMap<String, Vec<String>>, work: &Path) -> Result<Value, String> {
    // Each system is read at the same time as the others, since most of that is waiting for it.
    let sampled: Vec<Result<Value, String>> = std::thread::scope(|scope| {
        let reading: Vec<_> = sources
            .iter()
            .map(|(source, connector)| {
                scope.spawn(move || {
                    let out_dir = work.join(source);
                    std::fs::create_dir_all(&out_dir).map_err(|e| e.to_string())?;
                    connectors.sample(source, connector, &out_dir, SAMPLE_ROWS, only.get(source).map(Vec::as_slice)).map_err(|e| format!("Can't read `{source}`: {e}"))
                })
            })
            .collect();
        reading.into_iter().map(|r| r.join().unwrap_or_else(|_| Err("Reading a source stopped unexpectedly.".to_string()))).collect()
    });
    let sampled = sampled.into_iter().collect::<Result<Vec<Value>, String>>()?;
    let mut problems = Vec::new();
    let mut read: Vec<(&str, String, &Value)> = Vec::new();
    for ((source, _), sampled) in sources.iter().zip(&sampled) {
        for entity in sampled["entities"].as_array().into_iter().flatten() {
            let label = format!("{source}.{}.{}", entity["schema"].as_str().unwrap_or_default(), entity["name"].as_str().unwrap_or_default());
            match entity["error"].as_str() {
                Some(error) => problems.push(json!({ "table": label, "problem": error })),
                None => read.push((source, label, entity)),
            }
        }
    }
    let mut tables: Vec<Value> = Vec::new();
    // Each unique column's values, for finding columns elsewhere that hold them.
    let mut keys: BTreeMap<String, Key> = BTreeMap::new();
    let mut held: Vec<(usize, usize, Vec<String>)> = Vec::new();
    for ((_, label, _), worked_out) in read.iter().zip(profile_tables(&read)?) {
        let (table, values) = match worked_out {
            Ok(found) => found,
            Err(why) => {
                problems.push(json!({ "table": label, "problem": format!("It was read, but couldn't be worked out: {why}") }));
                continue;
            }
        };
        let table_index = tables.len();
        for (column_index, values) in values.into_iter().enumerate() {
            if table["columns"][column_index]["unique"] == true && !values.is_empty() {
                keys.insert(format!("{label}.{}", table["columns"][column_index]["name"].as_str().unwrap_or_default()), Key::new(table_index, column_index, &values, &table));
            }
            held.push((table_index, column_index, values.into_iter().take(MOST_VALUES_TO_LOOK_UP as usize).collect()));
        }
        tables.push(table);
    }
    let columns: Vec<Vec<String>> = tables.iter().map(columns_of).collect();
    look_up(connectors, sources, &tables, &held, &mut keys);
    // A column whose values are nearly all in another table's key probably links to it, whatever it's called.
    for (table_index, column_index, values) in &held {
        if values.is_empty() {
            continue;
        }
        let few = values.len() < LEAST_VALUES_FOR_A_LINK;
        let column = &tables[*table_index]["columns"][*column_index];
        let name = column["name"].as_str().unwrap_or_default();
        let own = Numbers::of(column, values);
        let as_keys: Vec<String> = values.iter().map(|v| as_a_key(v)).collect();
        // Whether it has the same name, how much of it is there, how many rows the other table has, its name, and whether
        // it's written differently.
        let mut found: Vec<(bool, f64, usize, String, bool)> = Vec::new();
        for (label, key) in &keys {
            // A copy of a table, or another year's part of it, holds the same values without linking to it.
            if key.table == *table_index && key.column == *column_index || key.table != *table_index && columns[key.table] == columns[*table_index] {
                continue;
            }
            // Its own numbering, or a small count, is found in any long list of numbers from one, so it takes the same
            // name for either to look like a link, and `id` is everyone's.
            let theirs = &tables[key.table]["columns"][key.column];
            let same_name = theirs["name"].as_str().is_some_and(|n| n.eq_ignore_ascii_case(name)) && !name.eq_ignore_ascii_case("id");
            if few && !same_name {
                continue;
            }
            if !same_name && own.as_ref().zip(key.numbers.as_ref()).is_some_and(|(own, key)| own.counts_up || own.highest < key.highest * LEAST_REACH) {
                continue;
            }
            // A few values with no match are normal, and they can make a column hold more values than the key.
            let least = if few { 1.0 } else { LINK_OVERLAP };
            if let Some(exact) = share_in(&key.members, values, least) {
                found.push((same_name, exact, key.rows, label.clone(), false));
            } else if let Some(alike) = share_in(&key.alike, &as_keys, least) {
                found.push((same_name, alike, key.rows, label.clone(), true));
            }
        }
        // One of the same name first, and then the closest in size, because a list of orders' customers is more likely to
        // be from the customer list than from a much longer list of numbers that happens to hold them.
        found.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.total_cmp(&a.1)).then(a.2.cmp(&b.2)));
        if !found.is_empty() {
            let links: Vec<Value> = found.iter().take(3).map(|(_, overlap, _, key, written)| {
                let mut link = json!({ "to": key, "overlap": (overlap * 100.0).round() / 100.0 });
                if *written {
                    link["written_differently"] = json!("They match once spaces around them and zeros in front are left out, so a binding has to write both the same way.");
                }
                link
            }).collect();
            tables[*table_index]["columns"][*column_index]["looks_like_link_to"] = json!(links);
        }
    }
    arrange(&mut tables);
    let total_rows: i64 = tables.iter().filter_map(|t| t["rows"].as_i64()).sum();
    Ok(json!({ "tables": tables, "problems": problems, "table_count": tables.len(), "total_rows": total_rows }))
}

/// For a column holding codes, how many rows have each code, and how many of those have a match in another table.
/// Nothing in a source says what `30` means, but which codes have shipments comes close. It quotes the codes, so it's
/// only for a model cleared for values, and a column that looks sensitive stays out of it.
pub fn compare_code(tables: &[Value], table: &str, column: &str, own_column: &str, other_table: &str, other_column: &str) -> Result<Value, String> {
    let find = |name: &str| tables.iter().find(|t| t["table"] == name).ok_or_else(|| format!("There's no table `{name}`."));
    let holds = |t: &Value, name: &str| t["columns"].as_array().into_iter().flatten().find(|c| c["name"] == name).cloned().ok_or_else(|| format!("`{}` has no column `{name}`.", t["table"].as_str().unwrap_or_default()));
    let (first, second) = (find(table)?, find(other_table)?);
    let code = holds(first, column)?;
    holds(first, own_column)?;
    holds(second, other_column)?;
    if code.get("sensitive").is_some() {
        return Err(format!("`{column}` looks sensitive, so its values stay out of this."));
    }
    if code["different_values"].as_i64().unwrap_or(i64::MAX) > FEW_VALUES {
        return Err(format!("`{column}` has too many different values to be a code."));
    }
    let file = |t: &Value| text(t["file"].as_str().unwrap_or_default());
    let db = Connection::open_in_memory().map_err(|e| e.to_string())?;
    let rows = strings(
        &db,
        &format!(
            "SELECT CAST(a.{code} AS VARCHAR), count(*)::VARCHAR, count(*) FILTER (WHERE m.v IS NOT NULL)::VARCHAR
             FROM read_parquet({first}) a
             LEFT JOIN (SELECT DISTINCT CAST({theirs} AS VARCHAR) AS v FROM read_parquet({second})) m ON m.v = CAST(a.{own} AS VARCHAR)
             GROUP BY 1 ORDER BY count(*) DESC, 1",
            code = quote(column),
            own = quote(own_column),
            theirs = quote(other_column),
            first = file(first),
            second = file(second),
        ),
    )
    .map_err(|e| for_a_model(&e.to_string()))?;
    let number = |v: &Option<String>| v.as_deref().and_then(|n| n.parse::<i64>().ok());
    let mut out = json!({ "codes": rows.iter().map(|r| json!({ "code": r[0], "rows": number(&r[1]), "with_a_match": number(&r[2]) })).collect::<Vec<_>>() });
    let partly: Vec<&Value> = [first, second].into_iter().filter(|t| t["rows"] != t["read"]).map(|t| &t["table"]).collect();
    if !partly.is_empty() {
        out["note"] = json!(format!("Only part of {} was read, so a code can look unmatched only because its matches weren't read.", partly.iter().filter_map(|t| t.as_str()).collect::<Vec<_>>().join(" and ")));
    }
    Ok(out)
}

/// The profile without anything quoted from the source, for keeping once drafting is over.
pub fn without_values(profile: &Value) -> Value {
    let mut out = profile.clone();
    for table in out["tables"].as_array_mut().into_iter().flatten() {
        for column in table["columns"].as_array_mut().into_iter().flatten() {
            if let Some(map) = column.as_object_mut() {
                for key in ["top_values", "samples", "lowest", "highest"] {
                    map.remove(key);
                }
            }
        }
    }
    out
}

/// A table as a model may see it: without any values unless it's cleared for them, and never where its files are.
pub fn for_model(table: &Value, samples_allowed: bool) -> Value {
    let mut out = if samples_allowed { table.clone() } else { without_values(&json!({ "tables": [table] }))["tables"][0].clone() };
    if let Some(map) = out.as_object_mut() {
        map.remove("file");
    }
    out
}

/// One line about a table, for listing many.
fn in_brief(table: &Value) -> Value {
    let columns = table["columns"].as_array();
    let names: Vec<&str> = columns.into_iter().flatten().filter_map(|c| c["name"].as_str()).take(12).collect();
    let mut brief = Map::new();
    brief.insert("table".to_string(), table["table"].clone());
    brief.insert("rows".to_string(), table["rows"].clone());
    brief.insert("columns".to_string(), json!(names));
    for said in ["linked_from", "same_columns_as"] {
        if let Some(value) = table.get(said) {
            brief.insert(said.to_string(), value.clone());
        }
    }
    if columns.is_some_and(|c| c.len() > 12) {
        brief.insert("more_columns".to_string(), json!(columns.map_or(0, Vec::len) - 12));
    }
    Value::Object(brief)
}

#[cfg(test)]
mod tests {
    use super::{Column, arrange, as_a_key, for_a_model, list, looks_sensitive, profile, shape, shape_quoted, tell};
    use serde_json::{Value, json};
    use std::path::{Path, PathBuf};

    /// How well the profile finds what's true of a real or made-up system, for a person to read: how long it takes, and
    /// which of the links it's told of come first, or at all. `scripts/messy_erp.py` makes one and says its links.
    ///
    ///     SEPIA_SOURCE_MESSY_DSN=... SEPIA_MESSY_LINKS='{"auf_k.kdnr": "kd_st.kdnr"}' cargo test -p sepia-worker --bin sepia-worker measure -- --ignored --nocapture
    #[test]
    #[ignore = "it measures a system someone sets up"]
    fn measure_a_messy_system() {
        let python = std::env::var("SEPIA_PYTHON").unwrap_or_else(|_| "python".to_string());
        let connectors = crate::source::Connectors::new(python.split_whitespace().map(str::to_string).collect(), Path::new(env!("CARGO_MANIFEST_DIR")).join("../../connectors"), None);
        let work: PathBuf = std::env::temp_dir().join(format!("sepia-messy-{}", std::process::id()));
        let started = std::time::Instant::now();
        let found = profile(&connectors, &[("messy".to_string(), "postgres".to_string())], &Default::default(), &work).unwrap();
        let took = started.elapsed();
        let _ = std::fs::remove_dir_all(&work);
        let short = |name: &str| name.trim_start_matches("messy.").trim_start_matches("public.").to_string();
        let mut said: std::collections::BTreeMap<String, Vec<Value>> = Default::default();
        for table in found["tables"].as_array().unwrap() {
            for column in table["columns"].as_array().unwrap() {
                if let Some(links) = column["looks_like_link_to"].as_array() {
                    said.insert(format!("{}.{}", short(table["table"].as_str().unwrap()), column["name"].as_str().unwrap()), links.clone());
                }
            }
        }
        let links: std::collections::BTreeMap<String, String> = serde_json::from_str(&std::env::var("SEPIA_MESSY_LINKS").expect("SEPIA_MESSY_LINKS says the links that are really there")).unwrap();
        let (mut first, mut listed) = (0, 0);
        for (from, to) in &links {
            let names: Vec<String> = said.get(from).into_iter().flatten().map(|l| short(l["to"].as_str().unwrap())).collect();
            first += usize::from(names.first() == Some(to));
            listed += usize::from(names.contains(to));
            println!("{} {from} -> {to}: {names:?}", if names.first() == Some(to) { "ok  " } else if names.contains(to) { "low " } else { "MISS" });
        }
        let others: Vec<&String> = said.keys().filter(|k| !links.contains_key(*k)).collect();
        println!("{} tables in {:.1?}: {first} of {} links first, {listed} listed, and {} other columns said to link: {:?}", found["table_count"], took, links.len(), others.len(), others.iter().take(12).collect::<Vec<_>>());
        println!("problems: {}", found["problems"]);
    }

    #[test]
    fn a_model_sees_the_tables_others_link_to_first_and_copies_as_one() {
        let table = |name: &str, rows: i64, columns: &[(&str, Option<&str>)]| {
            let columns: Vec<Value> = columns.iter().map(|(n, to)| match to { Some(to) => json!({ "name": n, "looks_like_link_to": [{ "to": to }] }), None => json!({ "name": n }) }).collect();
            json!({ "table": format!("erp.public.{name}"), "source": "erp", "rows": rows, "columns": columns })
        };
        let mut tables = vec![
            table("empty", 0, &[("id", None)]),
            table("kd_bak", 10, &[("kdnr", None), ("nm", None)]),
            table("kd", 40, &[("kdnr", None), ("nm", None)]),
            table("log", 900, &[("am", None)]),
            table("auf", 80, &[("aufnr", None), ("kdnr", Some("erp.public.kd.kdnr"))]),
        ];
        arrange(&mut tables);
        let names = |said: &Value| -> Vec<String> { said["tables"].as_array().unwrap().iter().map(|t| t["table"].as_str().unwrap().trim_start_matches("erp.public.").to_string()).collect() };
        let all = list(&tables, "", 0, 60);
        assert_eq!(names(&all), ["kd", "log", "auf"], "{all}");
        assert_eq!((all["total"].as_u64(), all["empty_left_out"].as_u64(), all["more"].as_bool()), (Some(5), Some(1), Some(false)), "{all}");
        assert_eq!(all["tables"][0]["others_with_the_same_columns"], json!({ "count": 1, "such_as": ["erp.public.kd_bak"] }));
        assert_eq!((names(&list(&tables, "KD", 0, 60)), names(&list(&tables, "", 1, 1))), (vec!["kd".to_string(), "kd_bak".to_string()], vec!["log".to_string()]));
    }

    #[test]
    fn a_number_is_the_same_key_with_or_without_its_zeros() {
        assert_eq!((as_a_key(" 0000100023 "), as_a_key("100023")), ("100023".to_string(), "100023".to_string()));
        assert_eq!((as_a_key("000"), as_a_key("0"), as_a_key("A-007")), ("0".to_string(), "0".to_string(), "A-007".to_string()));
    }

    #[test]
    fn passports_ids_and_names_look_sensitive() {
        let db = duckdb::Connection::open_in_memory().unwrap();
        let sensitive = |table: &str, name: &str| {
            let (_, told) = tell(&db, table, &[Column { name: name.to_string(), ty: "VARCHAR".to_string() }]).unwrap();
            looks_sensitive(name, &told[0].like).is_some()
        };
        db.execute_batch("CREATE TABLE crew (pp_no VARCHAR, ausweis_nr VARCHAR, vorname VARCHAR, rank VARCHAR); INSERT INTO crew VALUES ('C01X00T47', 'L01X00T47', 'Anna', 'Master');").unwrap();
        for column in ["pp_no", "ausweis_nr", "vorname"] {
            assert!(sensitive("crew", column), "{column}");
        }
        assert!(!sensitive("crew", "rank"));
        db.execute_batch("CREATE TABLE kd (kdnr VARCHAR, belnr VARCHAR, a VARCHAR, b VARCHAR); INSERT INTO kd VALUES ('0000100023', '0010002345', '+49 89 1234567', '0049891234567');").unwrap();
        for (column, phone) in [("kdnr", false), ("belnr", false), ("a", true), ("b", true)] {
            assert_eq!(sensitive("kd", column), phone, "{column}");
        }
    }

    #[test]
    fn a_quoted_value_becomes_its_shape() {
        assert_eq!(shape_quoted("`on`: the value '31.12.2026' doesn't fit a date."), "`on`: the value '99.99.9999' doesn't fit a date.");
        assert_eq!(shape_quoted("`st`: 'Firma Geheimnis 1' isn't an allowed value."), "`st`: 'AAAAA AAAAAAAAA 9' isn't an allowed value.");
        assert_eq!(shape_quoted("Could not convert string 'abc' to INT32"), "Could not convert string 'AAA' to INT32");
    }

    #[test]
    fn a_quote_in_a_value_doesnt_let_the_rest_out() {
        assert_eq!(shape_quoted("`on`: the value 'it' isn't secret' doesn't fit a date."), "`on`: the value 'AA' AAA'A AAAAAA' doesn't fit a date.");
    }

    #[test]
    fn plain_words_stay_as_they_are() {
        let text = "This binding doesn't run: it's wrong, and the source's table isn't there.";
        assert_eq!(shape_quoted(text), text);
    }

    #[test]
    fn any_script_has_a_shape() {
        assert_eq!(shape("Müller 12"), "AAAAAA 99");
        assert_eq!(shape("Иван"), "AAAA");
        assert_eq!(shape("株式会社"), "AAAA");
        assert_eq!(shape("€5 ☺"), "?9 ?");
    }

    #[test]
    fn an_error_about_a_value_keeps_only_its_kind() {
        let said = for_a_model("This binding doesn't run against the source: Invalid Input Error: Could not parse string \"Firma\" according to format specifier \"%d\"");
        assert!(!said.contains("Firma"), "{said}");
        assert!(said.starts_with("This binding doesn't run against the source: Invalid Input Error, on a value."), "{said}");
        let names = for_a_model("This binding doesn't run against the source: Binder Error: Referenced column \"nm2\" not found in FROM clause!");
        assert!(names.contains("nm2"), "{names}");
        let locked = for_a_model("This binding doesn't run against the source: Permission Error: Cannot access file \"C:/x/secret.txt\" - file system operations are disabled by configuration");
        assert!(locked.ends_with("Permission Error. A binding can only read the source's tables, and nothing else on this machine."), "{locked}");
        let store = for_a_model("The load failed, and nothing changed: db error: ERROR: invalid input syntax for type integer: \"Firma\"");
        assert!(!store.contains("Firma"), "{store}");
    }
}
