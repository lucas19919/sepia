//! The profiler: what's in a source, worked out on this machine, so a model can draft from what's really there.
//! Column names alone aren't enough, because `KUNNR` says little, so it reads a sample of each table and works out
//! keys, how full each column is, value patterns, which columns look like links, and which look sensitive.
//!
//! What it finds comes in two kinds. Statistics and shapes describe the data without quoting it. Values quote it, so
//! they're kept apart, in `top_values`, `samples`, `lowest` and `highest`, and only reach a model that's cleared for
//! them. A column that looks sensitive keeps none of them, and no shapes either.

use crate::source::Connectors;
use duckdb::Connection;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, HashSet};
use std::path::Path;

/// How many rows of each table it reads.
pub const SAMPLE_ROWS: u64 = 20_000;

/// A column with this few values gets them all listed, because it's probably a code with a meaning.
const FEW_VALUES: i64 = 30;

/// How much of a column has to be found in another table's key for it to look like a link.
const LINK_OVERLAP: f64 = 0.95;

/// A column needs this many different values to be judged, or a status code would look like a link to anything.
const LEAST_VALUES_FOR_A_LINK: usize = 5;

const MOST_VALUES_TO_LOOK_UP: u64 = 200;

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
    ("phone numbers", r"(\+|00)[0-9][0-9 ()/-]{7,18}"),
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

fn number(db: &Connection, sql: &str) -> Result<i64, duckdb::Error> {
    db.prepare(sql)?.query_row([], |r| r.get::<_, i64>(0))
}

/// Why a column looks sensitive, if it does, from its name and from what its values look like.
fn looks_sensitive(db: &Connection, from: &str, name: &str, is_string: bool) -> Result<Option<String>, duckdb::Error> {
    let lower = name.to_lowercase();
    if is_string {
        let column = quote(name);
        let shares: Vec<String> = VALUE_PATTERNS
            .iter()
            .map(|(_, pattern)| format!("avg(CASE WHEN regexp_full_match(CAST({column} AS VARCHAR), {}) THEN 1.0 ELSE 0.0 END)::VARCHAR", text(pattern)))
            .collect();
        let found = strings(db, &format!("SELECT {} FROM {from} WHERE {column} IS NOT NULL", shares.join(", ")))?;
        for (i, (what, _)) in VALUE_PATTERNS.iter().enumerate() {
            let share = found.first().and_then(|r| r[i].as_deref()).and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0);
            if share > 0.5 {
                return Ok(Some(format!("Its values look like {what}.")));
            }
        }
    }
    if let Some(hint) = SENSITIVE_NAMES.iter().find(|hint| lower.contains(*hint)) {
        return Ok(Some(format!("Its name contains `{hint}`.")));
    }
    Ok(None)
}

/// How DuckDB writes a value's shape. Digits become 9 and letters A, in any script, and anything else that isn't
/// plain punctuation becomes `?`, so a name in Cyrillic or with an umlaut says no more than one in ASCII.
const SHAPE_SQL: &str = r"regexp_replace(regexp_replace(regexp_replace(v, '\p{N}', '9', 'g'), '[\p{L}\p{M}]', 'A', 'g'), '[^ -~]', '?', 'g')";

/// A value's shape: `GL-0123` and `20260401` say what they are without saying what they hold.
fn shapes(db: &Connection, from: &str, name: &str, rows: i64) -> Result<Value, duckdb::Error> {
    let column = quote(name);
    let found = strings(
        db,
        &format!(
            "SELECT CASE WHEN length(v) > 24 THEN 'long text' ELSE {SHAPE_SQL} END AS shape, count(*)::VARCHAR
             FROM (SELECT CAST({column} AS VARCHAR) AS v FROM {from} WHERE {column} IS NOT NULL) GROUP BY 1 ORDER BY count(*) DESC, 1 LIMIT 4"
        ),
    )?;
    Ok(Value::Array(
        found
            .into_iter()
            .map(|r| {
                let count: f64 = r[1].as_deref().and_then(|c| c.parse().ok()).unwrap_or(0.0);
                json!({ "shape": r[0], "share": (count / rows.max(1) as f64 * 100.0).round() / 100.0 })
            })
            .collect(),
    ))
}

/// The same shape as `SHAPE_SQL`, for text that's already here.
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

/// One column's statistics, and its values kept apart.
fn profile_column(db: &Connection, from: &str, name: &str, ty: &str, declared: &str, nullable: bool, rows: i64) -> Result<(Value, Vec<String>), duckdb::Error> {
    let column = quote(name);
    let is_string = is_string_type(ty);
    let nulls = number(db, &format!("SELECT count(*) FILTER (WHERE {column} IS NULL) FROM {from}"))?;
    let distinct = number(db, &format!("SELECT count(DISTINCT {column}) FROM {from}"))?;
    let sensitive = looks_sensitive(db, from, name, is_string)?;
    let mut out = json!({
        "name": name,
        "type": declared,
        "nullable": nullable,
        "empty_share": (nulls as f64 / rows.max(1) as f64 * 100.0).round() / 100.0,
        "different_values": distinct,
        "unique": rows > 0 && nulls == 0 && distinct == rows,
    });
    if let Some(why) = &sensitive {
        // Not even a shape, because an address's shape still says how long each part of it is.
        out["sensitive"] = json!(why);
        return Ok((out, Vec::new()));
    }
    out["shapes"] = shapes(db, from, name, rows)?;
    if is_string {
        let lengths = strings(db, &format!("SELECT min(length({column}))::VARCHAR, max(length({column}))::VARCHAR FROM {from}"))?;
        if let Some(row) = lengths.first() {
            out["length"] = json!([row[0].as_deref().and_then(|v| v.parse::<i64>().ok()), row[1].as_deref().and_then(|v| v.parse::<i64>().ok())]);
        }
    } else if let Ok(Some(row)) = strings(db, &format!("SELECT min({column})::VARCHAR, max({column})::VARCHAR FROM {from}")).as_ref().map(|r| r.first()) {
        out["lowest"] = json!(row[0]);
        out["highest"] = json!(row[1]);
    }
    if distinct <= FEW_VALUES {
        let values = strings(db, &format!("SELECT CAST({column} AS VARCHAR), count(*)::VARCHAR FROM {from} WHERE {column} IS NOT NULL GROUP BY 1 ORDER BY count(*) DESC, 1"))?;
        out["top_values"] = Value::Array(values.into_iter().map(|r| json!({ "value": r[0], "count": r[1].as_deref().and_then(|c| c.parse::<i64>().ok()) })).collect());
    } else {
        let values = strings(db, &format!("SELECT DISTINCT CAST({column} AS VARCHAR) FROM {from} WHERE {column} IS NOT NULL ORDER BY 1 LIMIT 3"))?;
        out["samples"] = Value::Array(values.into_iter().map(|r| json!(r[0])).collect());
    }
    if !could_be_a_key(ty) {
        return Ok((out, Vec::new()));
    }
    // A key is kept whole, and a column to look up in the keys only needs enough to judge it.
    let most = if out["unique"] == true { SAMPLE_ROWS } else { MOST_VALUES_TO_LOOK_UP };
    let values = strings(db, &format!("SELECT DISTINCT CAST({column} AS VARCHAR) FROM {from} WHERE {column} IS NOT NULL LIMIT {most}"))?.into_iter().filter_map(|mut r| r.remove(0)).collect();
    Ok((out, values))
}

/// One table's profile, and each column's values for looking for links.
fn profile_table(db: &Connection, source: &str, entity: &Value, label: &str) -> Result<(Value, Vec<Vec<String>>), String> {
    let file = entity["file"].as_str().unwrap_or_default().replace('\\', "/");
    let from = format!("read_parquet({})", text(&file));
    let rows = number(db, &format!("SELECT count(*) FROM {from}")).map_err(|e| e.to_string())?;
    let described = strings(db, &format!("SELECT column_name, column_type FROM (DESCRIBE SELECT * FROM {from})")).map_err(|e| e.to_string())?;
    let declared: BTreeMap<String, (String, bool)> = entity["columns"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|c| (c["name"].as_str().unwrap_or_default().to_string(), (c["type"].as_str().unwrap_or_default().to_string(), c["nullable"].as_bool().unwrap_or(true))))
        .collect();
    let mut columns = Vec::new();
    let mut held = Vec::new();
    for row in described {
        let (column, ty) = (row[0].clone().unwrap_or_default(), row[1].clone().unwrap_or_default());
        let (declared_type, nullable) = declared.get(&column).cloned().unwrap_or((ty.clone(), true));
        let (profiled, values) = profile_column(db, &from, &column, &ty, &declared_type, nullable, rows).map_err(|e| format!("`{column}`: {e}"))?;
        columns.push(profiled);
        held.push(values);
    }
    let mut unique_pairs = Vec::new();
    if rows > 0 && !columns.iter().any(|c| c["unique"] == true) {
        let names: Vec<&str> = columns.iter().filter(|c| c["empty_share"] == 0.0).filter_map(|c| c["name"].as_str()).take(COLUMNS_TRIED_AS_PAIRS).collect();
        for (i, first) in names.iter().enumerate() {
            for second in &names[i + 1..] {
                let (a, b) = (quote(first), quote(second));
                if number(db, &format!("SELECT count(*) FROM (SELECT DISTINCT {a}, {b} FROM {from})")).map_err(|e| e.to_string())? == rows {
                    unique_pairs.push(json!([first, second]));
                }
            }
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

/// Reads each source's tables and works out what's in them. Nothing leaves this machine, and a table that can't be
/// worked out is reported without stopping the rest.
pub fn profile(connectors: &Connectors, sources: &[(String, String)], only: &std::collections::HashMap<String, Vec<String>>, work: &Path) -> Result<Value, String> {
    let db = Connection::open_in_memory().map_err(|e| e.to_string())?;
    let mut tables: Vec<Value> = Vec::new();
    let mut problems = Vec::new();
    // Each unique column's values, for finding columns elsewhere that hold them.
    let mut keys: BTreeMap<String, HashSet<String>> = BTreeMap::new();
    let mut held: Vec<(usize, usize, Vec<String>)> = Vec::new();
    for (source, connector) in sources {
        let out_dir = work.join(source);
        std::fs::create_dir_all(&out_dir).map_err(|e| e.to_string())?;
        let sampled = connectors.sample(source, connector, &out_dir, SAMPLE_ROWS, only.get(source).map(Vec::as_slice)).map_err(|e| format!("Can't read `{source}`: {e}"))?;
        for entity in sampled["entities"].as_array().into_iter().flatten() {
            let (schema, name) = (entity["schema"].as_str().unwrap_or_default(), entity["name"].as_str().unwrap_or_default());
            let label = format!("{source}.{schema}.{name}");
            if let Some(error) = entity["error"].as_str() {
                problems.push(json!({ "table": label, "problem": error }));
                continue;
            }
            let (table, values) = match profile_table(&db, source, entity, &label) {
                Ok(found) => found,
                Err(why) => {
                    problems.push(json!({ "table": label, "problem": format!("It was read, but couldn't be worked out: {why}") }));
                    continue;
                }
            };
            let table_index = tables.len();
            for (column_index, values) in values.into_iter().enumerate() {
                if table["columns"][column_index]["unique"] == true && !values.is_empty() {
                    keys.insert(format!("{label}.{}", table["columns"][column_index]["name"].as_str().unwrap_or_default()), values.iter().cloned().collect());
                }
                held.push((table_index, column_index, values.into_iter().take(MOST_VALUES_TO_LOOK_UP as usize).collect()));
            }
            tables.push(table);
        }
    }
    // A column whose values are nearly all in another table's key probably links to it, whatever it's called.
    for (table_index, column_index, values) in &held {
        if values.len() < LEAST_VALUES_FOR_A_LINK {
            continue;
        }
        let own = format!("{}.{}", tables[*table_index]["table"].as_str().unwrap_or_default(), tables[*table_index]["columns"][*column_index]["name"].as_str().unwrap_or_default());
        let mut found: Vec<(f64, usize, String)> = Vec::new();
        for (key, members) in &keys {
            // A few values with no match are normal, and they can make a column hold more values than the key.
            if *key == own {
                continue;
            }
            let overlap = values.iter().filter(|v| members.contains(*v)).count() as f64 / values.len() as f64;
            if overlap >= LINK_OVERLAP {
                found.push((overlap, members.len(), key.clone()));
            }
        }
        // The closest in size first, because a list of orders' customers is more likely to be from the customer list
        // than from a much longer list of numbers that happens to hold them.
        found.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        if !found.is_empty() {
            let links: Vec<Value> = found.iter().take(3).map(|(overlap, _, key)| json!({ "to": key, "overlap": (overlap * 100.0).round() / 100.0 })).collect();
            tables[*table_index]["columns"][*column_index]["looks_like_link_to"] = json!(links);
        }
    }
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
pub fn in_brief(table: &Value) -> Value {
    let columns = table["columns"].as_array();
    let names: Vec<&str> = columns.into_iter().flatten().filter_map(|c| c["name"].as_str()).take(12).collect();
    let mut brief = Map::new();
    brief.insert("table".to_string(), table["table"].clone());
    brief.insert("rows".to_string(), table["rows"].clone());
    brief.insert("columns".to_string(), json!(names));
    if columns.is_some_and(|c| c.len() > 12) {
        brief.insert("more_columns".to_string(), json!(columns.map_or(0, Vec::len) - 12));
    }
    Value::Object(brief)
}

#[cfg(test)]
mod tests {
    use super::{for_a_model, looks_sensitive, shape, shape_quoted};

    #[test]
    fn passports_ids_and_names_look_sensitive() {
        let db = duckdb::Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE crew (pp_no VARCHAR, ausweis_nr VARCHAR, vorname VARCHAR, rank VARCHAR); INSERT INTO crew VALUES ('C01X00T47', 'L01X00T47', 'Anna', 'Master');").unwrap();
        for column in ["pp_no", "ausweis_nr", "vorname"] {
            assert!(looks_sensitive(&db, "crew", column, true).unwrap().is_some(), "{column}");
        }
        assert!(looks_sensitive(&db, "crew", "rank", true).unwrap().is_none());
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
