//! What kind of thing each column holds, by its values and its heading.

use super::*;
use crate::engine::Refusal;
use crate::import::{Order, Reading, is_nothing, parse_number, read_date};
use crate::lexicon;
use crate::sheets::{Cell, Table};
use std::collections::BTreeSet;

fn is_email(text: &str) -> bool {
    let Some((local, domain)) = text.split_once('@') else { return false };
    !local.is_empty() && !local.contains(char::is_whitespace) && domain.contains('.') && !domain.contains(['@', ' ']) && !domain.starts_with('.') && !domain.ends_with('.')
}

fn has_currency(text: &str) -> bool {
    crate::import::has_a_sign(text) || text.split_whitespace().any(|w| w.len() == 3 && w.chars().all(|c| c.is_ascii_uppercase()) && w.chars().all(|c| c.is_ascii_alphabetic()))
}

/// Whether a column's name says it holds days, so whole numbers in it are Excel's dates.
fn names_a_day(name: &str) -> bool {
    let n = name.to_lowercase();
    ["date", "datum", "_on", " on", "day", "tag", "termin", "deadline", "due", "geburt", "birth"].iter().any(|w| n.contains(w))
}

/// Whether text is a day read in an order, and not only a time or a number.
fn is_a_day(text: &str, order: Order) -> bool {
    !text.contains(':') && read_date(text, Some(order)).is_ok()
}

/// What a column's header says is a code rather than a count, in any of the languages the lists know.
fn names_codes(header: &str) -> bool {
    if let Some((key, whole)) = meant(header) {
        if matches!(key, "phone" | "fax" | "postcode" | "vat_id" | "customer_number") {
            return true;
        }
        if whole {
            return false;
        }
    }
    let words: Vec<String> = snake(header).split('_').filter(|w| !w.is_empty()).map(str::to_string).collect();
    let code = |w: &String| lexicon::is("identifier", w) || w.ends_with("nummer") || (w.len() > 4 && w.ends_with("nr"));
    // `Order number` and `Номер заказа`, and not `Number of guests`.
    words.last().is_some_and(code) || (words.len() > 1 && lexicon::key(&words[0]) == "nomer")
}

/// Whether a column's header says it holds the name of a person or a firm.
pub(crate) fn is_a_name(header: &str) -> bool {
    matches!(meant(header), Some(("name" | "first_name" | "last_name" | "company", _)))
}

/// What a column holds, from its cells and its name.
pub fn kind_of(name: &str, cells: &[&Cell], reading: Reading<'_>) -> String {
    let yes_or_no = |t: &str| YES_NO.contains(&t.to_lowercase().as_str()) || lexicon::is("yes", t) || lexicon::is("no", t);
    if cells.is_empty() {
        return "none".to_string();
    }
    let texts: Vec<String> = cells.iter().map(|c| c.text()).collect();
    let all = |f: &dyn Fn(&Cell, &str) -> bool| cells.iter().zip(&texts).all(|(c, t)| f(c, t));
    if all(&|c, t| matches!(c, Cell::Bool(_)) || (yes_or_no(t) && !t.chars().all(|d| d.is_ascii_digit()))) {
        return "boolean".to_string();
    }
    // Days, all in one order: a column with 11/14/2026 in it has the month first everywhere.
    if [Order::Day, Order::Month].into_iter().any(|order| all(&|c, t| !matches!(c, Cell::Number(_)) && !t.chars().all(|c| c.is_ascii_digit()) && is_a_day(t, order))) {
        return "date".to_string();
    }
    if names_a_day(name) && all(&|c, _| matches!(c, Cell::Number(n) if n.fract() == 0.0 && (1.0..80_000.0).contains(n))) {
        return "date".to_string();
    }
    if all(&|c, t| !matches!(c, Cell::Number(_)) && has_currency(t) && crate::import::value_of(c, "money", &[], reading).is_ok()) {
        return "money".to_string();
    }
    // A code written with a leading zero, such as a postcode, is text, or the zero would be lost. So are a number with
    // a plus, which is a phone's, and one too long to be kept exactly.
    let number = |c: &Cell, t: &str| -> Option<f64> {
        let plain = crate::text::plain_digits(t);
        match c {
            Cell::Number(n) => Some(*n),
            _ if plain.len() > 1 && plain.starts_with('0') && !t.starts_with("0.") && !t.starts_with("0,") => None,
            _ if t.starts_with('+') || t.chars().filter(char::is_ascii_digit).count() > 15 => None,
            _ => parse_number(t, reading.decimal_comma),
        }
    };
    if all(&|c, t| number(c, t).is_some()) {
        let whole = cells.iter().zip(&texts).all(|(c, t)| number(c, t).is_some_and(|n| n.fract() == 0.0 && n.abs() < 9e15));
        // Whole numbers that say which one, rather than how many, are text: a phone, a postcode, a customer's number.
        // So are long ones that are all as long as each other, whatever the header says it in, unless it says an
        // amount.
        let long = |t: &String| crate::text::plain_digits(t).chars().filter(char::is_ascii_digit).count();
        let alike = long(&texts[0]) >= LONG_NUMBER && texts.iter().all(|t| long(t) == long(&texts[0]));
        if whole && (names_codes(name) || (alike && meant(name).is_none())) {
            return "string".to_string();
        }
        return if whole { "integer" } else { "decimal" }.to_string();
    }
    if all(&|_, t| is_email(t)) {
        return "email".to_string();
    }
    let distinct: BTreeSet<&str> = texts.iter().map(String::as_str).collect();
    let names: BTreeSet<String> = distinct.iter().map(|d| value_name(d)).collect();
    let fits_a_list = distinct.len() <= FEW_VALUES
        && cells.len() >= 4
        && distinct.len() * 2 <= cells.len()
        && texts.iter().all(|t| t.chars().count() <= LONGEST_CHOICE)
        && names.len() == distinct.len()
        && names.iter().all(|n| n.starts_with(|c: char| c.is_ascii_alphabetic()) && !RESERVED.contains(&n.as_str()));
    if fits_a_list {
        return "enum".to_string();
    }
    if texts.iter().any(|t| t.chars().count() > LONGEST_SHORT) {
        return "text".to_string();
    }
    "string".to_string()
}

/// Each column of a file, read.
pub fn profile(table: &Table, reading: Reading<'_>) -> Vec<Column> {
    table
        .headers
        .iter()
        .enumerate()
        .map(|(at, name)| {
            // Cells that stand for nothing, such as `N/A`, say nothing of the kind.
            let naming = is_a_name(name);
            let all: Vec<&Cell> = table.rows.iter().map(|(_, cells)| &cells[at]).filter(|c| !c.is_empty()).collect();
            let cells: Vec<&Cell> = all.iter().copied().filter(|c| !matches!(c, Cell::Text(t) if is_nothing(t, "string", naming))).collect();
            let mut seen: Vec<String> = Vec::new();
            let mut distinct = BTreeSet::new();
            for c in &cells {
                let t = c.text();
                if distinct.insert(t.clone()) && seen.len() <= FEW_VALUES {
                    seen.push(t);
                }
            }
            // Words such as `null` are left out too where what's left couldn't be text.
            let typed: Vec<&Cell> = all.iter().copied().filter(|c| !matches!(c, Cell::Text(t) if is_nothing(t, "integer", naming))).collect();
            let kind = match kind_of(name, &typed, reading).as_str() {
                "string" | "text" | "enum" | "email" | "none" => kind_of(name, &cells, reading),
                other => other.to_string(),
            };
            let few = distinct.len() <= FEW_VALUES;
            let either = match kind.as_str() {
                "date" => match crate::import::dates_in(cells.iter().filter_map(|c| if let Cell::Text(t) = c { Some(t.as_str()) } else { None })) {
                    crate::import::Dates::Either(example) => Some(example),
                    _ => None,
                },
                _ => None,
            };
            let mut nothing: Vec<String> = Vec::new();
            for c in &all {
                if let Cell::Text(t) = c
                    && is_nothing(t, &kind, naming)
                    && nothing.len() < EXAMPLES
                    && !nothing.contains(t)
                {
                    nothing.push(t.clone());
                }
            }
            Column {
                either,
                nothing,
                name: name.clone(),
                filled: cells.len(),
                distinct: distinct.len(),
                examples: seen.iter().take(EXAMPLES).cloned().collect(),
                choices: if few { seen } else { Vec::new() },
                kind,
            }
        })
        .collect()
}

/// A column's different values, as the file has them, up to `most`.
pub(super) fn distinct_values(table: &Table, column: &str, most: usize) -> Vec<String> {
    let Some(at) = table.headers.iter().position(|h| h == column) else { return Vec::new() };
    let mut out: Vec<String> = Vec::new();
    for (_, cells) in &table.rows {
        let t = cells[at].text();
        if !t.is_empty() && !out.contains(&t) {
            out.push(t);
            if out.len() >= most {
                break;
            }
        }
    }
    out
}

/// A value as CEL writes it in single quotes.
pub(crate) fn quoted(text: &str) -> String {
    let mut out = String::from("'");
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\'' => out.push_str("\\'"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            c => out.push(c),
        }
    }
    out.push('\'');
    out
}

pub(super) fn refused(code: &str, message: impl Into<String>, fix: impl Into<String>) -> Refusal {
    Refusal::new(code, message, fix)
}
