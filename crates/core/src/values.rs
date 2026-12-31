//! What a cell or a written value means: days, numbers, amounts, yes and no, as people write them in many languages.

use crate::sheets::Cell;
use serde_json::{Value, json};

/// What a row's cells mean, beyond the cells themselves.
#[derive(Clone, Copy, Default)]
pub struct Reading<'a> {
    /// A comma is the decimal mark, as in a CSV split by semicolons, which is how Excel saves one where it is.
    pub decimal_comma: bool,
    /// The currency of an amount written without one.
    pub currency: Option<&'a str>,
    /// The workbook counts its dates from 1904.
    pub from_1904: bool,
    /// Which of a date's day and month comes first, as in 03/04/2026, where its column or the person says.
    pub order: Option<Order>,
    /// The yen sign means yuan, as in a file in Chinese.
    pub yuan: bool,
}

/// Which comes first in a day written as numbers, such as 03/04/2026.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Order {
    Day,
    Month,
}

/// What a column's days say of their order.
#[derive(Debug, PartialEq)]
pub enum Dates {
    /// Each reads one way only, or the column says which comes first.
    Clear(Option<Order>),
    /// They'd all read either way, such as this one, so the person is asked once for the column.
    Either(String),
}

/// A day written as three numbers with the year last, whose day and month could be in either order: its two first
/// numbers. Days with dots between are always written day first.
pub fn either_way(text: &str) -> Option<(i64, i64)> {
    let written = crate::text::plain_digits(text.trim());
    let day_part = written.split(['T', ' ']).next()?;
    let mark = ['/', '-'].into_iter().find(|m| day_part.matches(*m).count() == 2)?;
    let parts: Vec<&str> = day_part.split(mark).collect();
    if parts[0].len() > 2 || parts.iter().any(|p| p.is_empty() || !p.chars().all(|c| c.is_ascii_digit())) {
        return None;
    }
    Some((parts[0].parse().ok()?, parts[1].parse().ok()?))
}

/// Works out from a whole column which of the day and the month comes first: one day over 12 settles it for them all.
pub fn dates_in<'a>(texts: impl Iterator<Item = &'a str>) -> Dates {
    let (mut day, mut month, mut unclear) = (false, false, None);
    for t in texts {
        match either_way(t) {
            Some((a, _)) if a > 12 => day = true,
            Some((_, b)) if b > 12 => month = true,
            Some((a, b)) if a != b && unclear.is_none() => unclear = Some(t.trim().to_string()),
            _ => {}
        }
    }
    match (day, month, unclear) {
        (true, false, _) => Dates::Clear(Some(Order::Day)),
        (false, true, _) => Dates::Clear(Some(Order::Month)),
        (false, false, Some(example)) => Dates::Either(example),
        _ => Dates::Clear(None),
    }
}

/// A day that could be read either way, as it's written and as it's read each way, for the person to choose from.
pub fn both_ways(example: &str) -> Value {
    json!({ "example": example, "day": read_date(example, Some(Order::Day)).ok(), "month": read_date(example, Some(Order::Month)).ok() })
}

// --- Cells into values ----------------------------------------------------------------------------------------------

/// Days from 1970-01-01 to a day, by the proleptic Gregorian calendar.
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The day that's `z` days from 1970-01-01.
fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + if m <= 2 { 1 } else { 0 }, m, d)
}

fn real_day(y: i64, m: i64, d: i64) -> bool {
    let long = [31, if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    (1..=9999).contains(&y) && (1..=12).contains(&m) && d >= 1 && d <= long[(m - 1) as usize]
}

fn written_day(y: i64, m: i64, d: i64) -> Option<String> {
    real_day(y, m, d).then(|| format!("{y:04}-{m:02}-{d:02}"))
}

/// The day an Excel date number stands for. Excel counts 1900 as a leap year, so its days up to February 1900 are
/// one off, and a workbook from old Mac Excel counts from 1904.
fn excel_day(serial: f64, from_1904: bool) -> Option<(i64, f64)> {
    if !(0.0..2_958_466.0).contains(&serial) {
        return None;
    }
    let whole = serial.floor() as i64;
    let base = if from_1904 {
        days_from_civil(1904, 1, 1)
    } else if whole >= 61 {
        days_from_civil(1899, 12, 30)
    } else {
        days_from_civil(1899, 12, 31)
    };
    Some((base + whole, serial - serial.floor()))
}

const DATE_HINT: &str = "Write it as 2026-07-01 or 01.07.2026";

/// A day as people write it: 2026-07-01, 1.7.2026, 2026/07/01, 1 July 2026, 2026年7月1日, or 01/07/2026 when the day or
/// the month is over 12.
pub fn parse_date(text: &str) -> Result<String, String> {
    read_date(text, None)
}

/// A year as it's written. Two digits are this century's up to 49, and the last one's from 50.
fn year(written: &str) -> i64 {
    let y = written.parse().unwrap_or(0);
    match written.len() {
        2 if y < 50 => 2000 + y,
        2 => 1900 + y,
        _ => y,
    }
}

/// A day with its month in words, in any of the languages the lexicon knows: 3 Nov 2026, Nov 3, 2026, 3 de noviembre
/// de 2026.
fn day_in_words(text: &str) -> Option<String> {
    let (mut month, mut numbers) = (None, Vec::new());
    let words: Vec<&str> = text.split([' ', ',', '.', '-', '/']).filter(|w| !w.is_empty()).collect();
    if words.len() > 7 {
        return None;
    }
    for word in words {
        // 3rd, 1er and 2º are 3, 1 and 2.
        let digits: String = word.chars().take_while(char::is_ascii_digit).collect();
        if !digits.is_empty() && word.chars().count() - digits.len() <= 2 {
            numbers.push(digits);
        } else if let Some(m) = crate::lexicon::month(word) {
            if month.replace(m).is_some() {
                return None;
            }
        } else if word.chars().count() > 9 {
            return None;
        }
    }
    let [a, b] = numbers.as_slice() else { return None };
    let (d, y) = if a.len() == 4 { (b, a) } else { (a, b) };
    if d.len() > 2 || !matches!(y.len(), 2 | 4) {
        return None;
    }
    written_day(year(y), month?, d.parse().ok()?)
}

/// A day, read with the order its column or the person says.
pub fn read_date(text: &str, order: Option<Order>) -> Result<String, String> {
    let t = text.trim();
    let bad = || format!("`{t}` isn't a date. {DATE_HINT}.");
    let mut written = crate::text::plain_digits(t);
    if written.contains(['年', '년']) {
        written = written.replace(['年', '년', '月', '월'], "-").replace(['日', '일'], " ").replace("- ", "-");
    }
    // 2026. 11. 3. and 3. 11. 2026 have spaces after their dots.
    let spaced = written.replace(". ", ".");
    let day_part = spaced.trim().split(['T', ' ']).next().unwrap_or(t).trim_end_matches('.');
    let numbers: Vec<&str> = day_part.split(['-', '.', '/']).collect();
    if numbers.len() != 3 || numbers.iter().any(|n| n.is_empty() || n.len() > 4 || !n.chars().all(|c| c.is_ascii_digit())) {
        return day_in_words(&written).ok_or_else(bad);
    }
    let n: Vec<i64> = numbers.iter().map(|n| n.parse().unwrap_or(0)).collect();
    let (y, day_first, month_first) = (year(numbers[2]), (n[1], n[0]), (n[0], n[1]));
    let found = if numbers[0].len() == 4 {
        written_day(n[0], n[1], n[2])
    } else if day_part.contains('.') {
        written_day(y, day_first.0, day_first.1)
    } else {
        let (m, d) = match order {
            _ if n[0] > 12 => day_first,
            _ if n[1] > 12 => month_first,
            Some(Order::Month) => month_first,
            Some(Order::Day) => day_first,
            None if n[0] == n[1] || day_part.contains('-') => day_first,
            None => return Err(format!("`{t}` could be the {}th of month {} or the {}th of month {}. {DATE_HINT}.", n[0], n[1], n[1], n[0])),
        };
        written_day(y, m, d)
    };
    found.ok_or_else(bad)
}

/// A time as ISO 8601 writes it, or with a clock after its day, or a day, which is taken as its start in UTC.
pub fn parse_time(text: &str, order: Option<Order>) -> Result<String, String> {
    let t = text.trim();
    let bad = || format!("`{t}` isn't a time. Write it as 2026-07-01T09:30:00Z, or as a date.");
    let written = crate::text::plain_digits(t);
    // The clock starts at the last word before the first colon.
    let split = written.find(':').and_then(|colon| written[..colon].rfind([' ', 'T']));
    let (day, rest) = match split {
        Some(at) => (written[..at].trim_end_matches(','), written[at + 1..].trim()),
        None => (written.as_str(), ""),
    };
    let day = read_date(day, order).map_err(|why| if why.contains("could be") { why } else { bad() })?;
    if rest.is_empty() {
        return Ok(format!("{day}T00:00:00Z"));
    }
    // 2:30 PM is 14:30.
    let upper = rest.to_ascii_uppercase();
    let half = [("AM", 0), ("PM", 12)].into_iter().find_map(|(mark, add)| upper.strip_suffix(mark).map(|clock| (clock.trim().to_string(), add)));
    let mut rest = rest.to_string();
    if let Some((clock, add)) = half {
        let (hour, minutes) = clock.split_once(':').ok_or_else(bad)?;
        let hour: u32 = hour.parse().ok().filter(|h| (1..=12).contains(h)).ok_or_else(bad)?;
        rest = format!("{:02}:{minutes}", hour % 12 + add);
    }
    let (clock, zone) = match rest.find(['Z', 'z', '+', '-']) {
        Some(at) => (&rest[..at], &rest[at..]),
        None => (rest.as_str(), "Z"),
    };
    let parts: Vec<&str> = clock.split(':').collect();
    let fine = (2..=3).contains(&parts.len())
        && parts.iter().enumerate().all(|(i, p)| {
            let whole = p.split('.').next().unwrap_or("");
            !whole.is_empty() && whole.len() <= 2 && whole.chars().all(|c| c.is_ascii_digit()) && whole.parse::<u32>().is_ok_and(|n| n < if i == 0 { 24 } else { 60 }) && (i == 2 || !p.contains('.')) && p.chars().all(|c| c.is_ascii_digit() || c == '.')
        });
    let zone_fine = zone.eq_ignore_ascii_case("z") || (zone.len() == 6 && zone.is_ascii() && zone[1..3].chars().all(|c| c.is_ascii_digit()) && &zone[3..4] == ":" && zone[4..].chars().all(|c| c.is_ascii_digit()));
    if !fine || !zone_fine {
        return Err(bad());
    }
    let clock = if parts[0].len() == 1 { format!("0{clock}") } else { clock.to_string() };
    let seconds = if parts.len() == 2 { ":00" } else { "" };
    Ok(format!("{day}T{clock}{seconds}{}", if zone.eq_ignore_ascii_case("z") { "Z" } else { zone }))
}

/// A number with either decimal mark, and its thousands marked or not: 1234.5, 1,234.5, 1.234,5 and 1 234,5. A lone
/// comma before three digits is a thousands mark, unless the file uses a comma for decimals.
pub fn parse_number(text: &str, decimal_comma: bool) -> Option<f64> {
    let mut t: String = crate::text::plain_digits(text.trim()).chars().filter(|c| !matches!(c, ' ' | '\u{a0}' | '\u{202f}' | '\'' | '’')).collect();
    let negative = t.starts_with('-') || (t.starts_with('(') && t.ends_with(')'));
    t = t.trim_start_matches(['-', '+', '(']).trim_end_matches(')').to_string();
    if t.is_empty() || !t.chars().all(|c| c.is_ascii_digit() || c == '.' || c == ',') {
        return None;
    }
    let (commas, dots) = (t.matches(',').count(), t.matches('.').count());
    let after = |mark: char| t.rsplit(mark).next().map(str::len).unwrap_or(0);
    let plain = if commas > 0 && dots > 0 {
        if t.rfind(',') > t.rfind('.') { t.replace('.', "").replace(',', ".") } else { t.replace(',', "") }
    } else if commas > 1 {
        t.replace(',', "")
    } else if commas == 1 {
        if after(',') == 3 && !decimal_comma { t.replace(',', "") } else { t.replace(',', ".") }
    } else if dots > 1 || (dots == 1 && after('.') == 3 && decimal_comma) {
        t.replace('.', "")
    } else {
        t
    };
    let n: f64 = plain.parse().ok()?;
    Some(if negative { -n } else { n })
}

/// The signs of currencies, the longer first, so `R$` isn't a dollar.
const SIGNS: [(&str, &str); 21] = [
    ("US$", "USD"), ("R$", "BRL"), ("C$", "CAD"), ("A$", "AUD"), ("NZ$", "NZD"), ("HK$", "HKD"), ("€", "EUR"), ("$", "USD"), ("£", "GBP"), ("¥", "JPY"), ("￥", "JPY"), ("₺", "TRY"), ("₽", "RUB"), ("₴", "UAH"),
    ("₹", "INR"), ("₩", "KRW"), ("₪", "ILS"), ("₫", "VND"), ("฿", "THB"), ("元", "CNY"), ("円", "JPY"),
];

/// Words that say a currency beside an amount, which aren't its three letters.
const SPOKEN: [(&str, &str); 6] = [("zł", "PLN"), ("kč", "CZK"), ("руб", "RUB"), ("руб.", "RUB"), ("грн", "UAH"), ("tl", "TRY")];

/// The currencies one sign is used for, so an amount written with it is in whichever of them the person gave.
const SHARED: [(&str, &[&str]); 3] = [("$", &["USD", "CAD", "AUD", "NZD", "MXN", "ARS", "CLP", "COP", "SGD", "HKD"]), ("¥", &["JPY", "CNY"]), ("￥", &["JPY", "CNY"])];

/// An amount and its currency, as `1.200,00 EUR`, `€ 1200`, `USD 99.50`, or a bare number in the currency given.
pub fn parse_money(cell: &Cell, reading: Reading<'_>) -> Result<Value, String> {
    let (amount, currency) = match cell {
        Cell::Number(n) => (Some(*n), None),
        _ => {
            let mut rest = crate::text::plain_digits(&cell.text());
            let mut currency = None;
            if let Some((sign, code)) = SIGNS.iter().find(|(s, _)| rest.contains(s)) {
                let given = reading.currency.map(str::to_uppercase).filter(|c| SHARED.iter().any(|(s, codes)| s == sign && codes.contains(&c.as_str())));
                let code = if reading.yuan && matches!(*sign, "¥" | "￥") { "CNY" } else { code };
                currency = Some(given.unwrap_or_else(|| code.to_string()));
                rest = rest.replace(sign, " ");
            }
            let words: Vec<String> = rest.split_whitespace().map(str::to_string).collect();
            let mut kept: Vec<&str> = Vec::new();
            for (i, w) in words.iter().enumerate() {
                let at_an_end = i == 0 || i + 1 == words.len();
                if at_an_end && w.len() == 3 && w.chars().all(|c| c.is_ascii_alphabetic()) {
                    currency = Some(w.to_uppercase());
                } else if let Some((_, code)) = SPOKEN.iter().find(|(s, _)| at_an_end && w.to_lowercase() == *s) {
                    currency = Some(code.to_string());
                } else {
                    kept.push(w);
                }
            }
            (parse_number(&kept.join(" "), reading.decimal_comma), currency)
        }
    };
    let amount = amount.ok_or_else(|| format!("`{}` isn't an amount. Write it as 1200.50 EUR.", cell.text()))?;
    let currency = currency.or_else(|| reading.currency.map(str::to_uppercase)).ok_or_else(|| format!("`{}` has no currency. Write it with one, as 1200.50 EUR, or give the column's currency.", cell.text()))?;
    if currency.len() != 3 || !currency.chars().all(|c| c.is_ascii_alphabetic()) {
        return Err(format!("`{currency}` isn't a currency. Give it as three letters, such as EUR."));
    }
    Ok(json!({ "amount": number(amount), "currency": currency }))
}

/// Whether text has a currency's sign or its word beside a number.
pub fn has_a_sign(text: &str) -> bool {
    SIGNS.iter().any(|(s, _)| text.contains(s)) || text.split_whitespace().any(|w| SPOKEN.iter().any(|(s, _)| w.to_lowercase() == *s))
}

/// What a spreadsheet or a database writes where there's nothing, whatever the field.
const NOTHING: [&str; 16] = ["n/a", "#n/a", "#nv", "#null!", "#value!", "#wert!", "#ref!", "#bezug!", "#div/0!", "#name?", "#num!", "#zahl!", "\\n", "н/д", "0000-00-00", "0000-00-00 00:00:00"];

/// What stands for nothing only in a field that isn't text, where it couldn't be anything else. In text, `NA` may be
/// Namibia and `None` a word.
const NOTHING_TYPED: [&str; 12] = ["na", "null", "none", "nil", "nan", "?", ".", "n.a.", "k.a.", "00.00.0000", "00/00/0000", "0000/00/00"];

/// Whether a cell's text stands for nothing in a field of a kind: a dash or a mark such as `N/A` anywhere, and words such
/// as `null` only where the kind can't hold a word. In text, `NULL` in capitals is a database's, unless the field
/// holds a name (`naming`), since people are called Null.
pub fn is_nothing(text: &str, kind: &str, naming: bool) -> bool {
    let t = text.trim();
    let said = t.to_lowercase();
    if NOTHING.contains(&said.as_str()) || (!t.is_empty() && t.chars().count() <= 3 && t.chars().all(|c| matches!(c, '-' | '–' | '—'))) {
        return true;
    }
    if matches!(kind, "string" | "text" | "email" | "enum") { t == "NULL" && !naming } else { NOTHING_TYPED.contains(&said.as_str()) }
}

pub fn number(n: f64) -> Value {
    if n.fract() == 0.0 && n.abs() < 9e15 { json!(n as i64) } else { serde_json::Number::from_f64(n).map(Value::Number).unwrap_or(Value::Null) }
}

/// Words people use for yes and no, in English and German.
///
/// The lexicon has the words of the other languages.
const YES: [&str; 8] = ["true", "yes", "y", "1", "x", "ja", "j", "wahr"];
const NO: [&str; 6] = ["false", "no", "n", "0", "nein", "falsch"];

/// Lower case, with spaces, hyphens and underscores left out, so `On hold`, `on-hold` and `on_hold` are the same.
pub fn squashed(s: &str) -> String {
    s.chars().filter(|c| !matches!(c, ' ' | '-' | '_' | '.')).flat_map(char::to_lowercase).collect()
}

/// What a cell means as a value of a parameter's type, or nothing for an empty cell. A record is looked up by the
/// caller, since only it may read.
pub fn value_of(cell: &Cell, ty: &str, values: &[String], reading: Reading<'_>) -> Result<Option<Value>, String> {
    if cell.is_empty() {
        return Ok(None);
    }
    let text = cell.text();
    if is_nothing(&text, ty, true) && !values.contains(&text) {
        return Ok(None);
    }
    let value = match ty {
        "string" | "text" => json!(text),
        "enum" => {
            let found = values.iter().find(|v| **v == text).or_else(|| values.iter().find(|v| squashed(v) == squashed(&text)));
            json!(found.ok_or_else(|| format!("`{text}` isn't one of: {}.", values.join(", ")))?)
        }
        "integer" => {
            let n = match cell {
                Cell::Number(n) => Some(*n),
                _ => parse_number(&text, reading.decimal_comma),
            };
            match n {
                Some(n) if n.fract() == 0.0 && n.abs() < 9e15 => json!(n as i64),
                _ => return Err(format!("`{text}` isn't a whole number.")),
            }
        }
        "decimal" => {
            let n = match cell {
                Cell::Number(n) => Some(*n),
                _ => parse_number(&text, reading.decimal_comma),
            };
            number(n.ok_or_else(|| format!("`{text}` isn't a number."))?)
        }
        "boolean" => match cell {
            Cell::Bool(b) => json!(b),
            _ if YES.contains(&text.to_lowercase().as_str()) || crate::lexicon::is("yes", &text) => json!(true),
            _ if NO.contains(&text.to_lowercase().as_str()) || crate::lexicon::is("no", &text) => json!(false),
            _ => return Err(format!("`{text}` isn't yes or no.")),
        },
        "date" => match cell {
            Cell::Number(n) => {
                let (days, _) = excel_day(*n, reading.from_1904).ok_or_else(|| format!("`{text}` isn't a date. {DATE_HINT}."))?;
                let (y, m, d) = civil_from_days(days);
                json!(format!("{y:04}-{m:02}-{d:02}"))
            }
            _ => json!(read_date(&text, reading.order)?),
        },
        "timestamp" => match cell {
            Cell::Number(n) => {
                let (days, part) = excel_day(*n, reading.from_1904).ok_or_else(|| format!("`{text}` isn't a time."))?;
                let (y, m, d) = civil_from_days(days);
                let seconds = (part * 86_400.0).round() as i64;
                json!(format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", seconds / 3600 % 24, seconds / 60 % 60, seconds % 60))
            }
            _ => json!(parse_time(&text, reading.order)?),
        },
        "money" => parse_money(cell, reading)?,
        other => return Err(format!("A {other} can't be imported yet. Leave this column out, and fill it in Sepia afterwards.")),
    };
    Ok(Some(value))
}
