//! What a page of a document says, read on this machine without a model, by the words any firm's paper uses. A labelled
//! value is a column with one cell, so `crate::drop` matches it as it does a spreadsheet's. It's exact only when the
//! page labels it as that field and it can be read one way.

use crate::drop::{self, Column};
use crate::values::{Reading, parse_date, squashed, value_of};
use crate::sheets::Cell;
use sepia_ontology::model::{Action, ObjectType, Ontology};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

/// The longest a label and a labelled value may be, in characters.
const LONGEST_LABEL: usize = 40;
const LONGEST_VALUE: usize = 160;

/// How many of a document's first lines may say what it is, and the most words such a line has.
const HEADING_LINES: usize = 12;
const HEADING_WORDS: usize = 5;

/// The most words a line that marks a document has, such as `Vertraulich - nur für den internen Gebrauch`.
const MARK_WORDS: usize = 7;

/// A passage of a document, as the document engine keeps it, with where it starts and ends in its page's text.
#[derive(Clone, Debug)]
pub struct Passage {
    pub index: i32,
    pub page: i32,
    pub start: usize,
    pub end: usize,
    pub text: String,
}

/// One page's text, put back together from its passages, which overlap.
#[derive(Clone, Debug)]
pub struct Page {
    pub number: i32,
    pub text: Vec<char>,
}

/// Where some words are: their page, and the characters of it they take up.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct At {
    pub page: i32,
    pub start: usize,
    pub end: usize,
}

/// A value the document labels.
#[derive(Clone, Debug)]
pub struct Said {
    pub label: String,
    pub value: String,
    pub at: At,
}

/// The passages the document engine gave, or keeps.
pub fn passages(chunks: &Value) -> Vec<Passage> {
    let number = |v: &Value| v.as_i64().unwrap_or(0).max(0);
    chunks
        .as_array()
        .into_iter()
        .flatten()
        .map(|c| Passage {
            index: number(&c["chunk_index"]) as i32,
            page: number(&c["page"]).max(1) as i32,
            start: number(&c["char_start"]) as usize,
            end: number(&c["char_end"]) as usize,
            text: c["text"].as_str().unwrap_or_default().to_string(),
        })
        .collect()
}

/// Each page's text, with every character where its passages say it is.
pub fn pages(passages: &[Passage]) -> Vec<Page> {
    let mut sorted: Vec<&Passage> = passages.iter().collect();
    sorted.sort_by_key(|p| (p.page, p.start));
    let mut out: Vec<Page> = Vec::new();
    for p in sorted {
        if out.last().is_none_or(|last| last.number != p.page) {
            out.push(Page { number: p.page, text: Vec::new() });
        }
        let page = &mut out.last_mut().expect("just pushed").text;
        // What's between two passages is the space they were trimmed of.
        while page.len() < p.start {
            page.push('\n');
        }
        let had = page.len() - p.start;
        page.extend(p.text.chars().skip(had));
    }
    out
}

/// The passage that holds these words, and where they are in it. Words over two passages are taken as far as the first
/// goes.
pub fn passage_at(passages: &[Passage], at: At) -> Option<(i32, usize, usize)> {
    let whole = passages.iter().find(|p| p.page == at.page && p.start <= at.start && at.end <= p.end);
    let p = whole.or_else(|| passages.iter().filter(|p| p.page == at.page && p.start <= at.start && at.start < p.end).max_by_key(|p| p.start))?;
    let start = at.start - p.start;
    let end = (at.end - p.start).min(p.text.chars().count());
    (start < end).then_some((p.index, start, end))
}

/// Where some words of a passage are in its page, as they stand or with their spaces and line breaks written
/// differently, or nothing if the passage doesn't hold them.
pub fn words_in(p: &Passage, words: &str) -> Option<At> {
    let wanted: Vec<char> = words.split_whitespace().collect::<Vec<_>>().join(" ").chars().collect();
    if wanted.is_empty() {
        return None;
    }
    // The passage with each run of spaces as one, and where each character came from.
    let mut flat: Vec<(char, usize)> = Vec::new();
    for (i, c) in p.text.chars().enumerate() {
        if !c.is_whitespace() {
            flat.push((c, i));
        } else if flat.last().is_some_and(|(l, _)| *l != ' ') {
            flat.push((' ', i));
        }
    }
    let at = flat.windows(wanted.len()).position(|w| w.iter().map(|(c, _)| c).eq(wanted.iter()))?;
    let (start, end) = (flat[at].1, flat[at + wanted.len() - 1].1 + 1);
    Some(At { page: p.page, start: p.start + start, end: p.start + end })
}

/// Each line of the document that holds anything, trimmed, with where it is. A table's row comes as one line with its
/// cells split by ` | `, and each cell counts as a line here: a label's value is in the cell after it, and a cell that
/// says `Confidential` marks the document as much as a line that does.
fn lines(pages: &[Page]) -> Vec<(String, At)> {
    let mut out = Vec::new();
    for page in pages {
        let mut start = 0;
        let ends = |at: usize| page.text[at] == '\n' || (page.text[at] == '|' && at > 0 && page.text[at - 1] == ' ' && page.text.get(at + 1).is_none_or(|c| c.is_whitespace()));
        for end in (0..page.text.len()).filter(|at| ends(*at)).chain([page.text.len()]) {
            let line = &page.text[start..end];
            let lead = line.iter().take_while(|c| c.is_whitespace()).count();
            let text: String = line.iter().collect::<String>().trim().to_string();
            if !text.is_empty() {
                let from = start + lead;
                out.push((text.clone(), At { page: page.number, start: from, end: from + text.chars().count() }));
            }
            start = end + 1;
        }
    }
    out
}

/// The document's lines as they read, for finding a record's title among them.
pub fn line_texts(pages: &[Page]) -> Vec<(String, At)> {
    lines(pages)
}

fn is_label(text: &str) -> bool {
    let n = text.chars().count();
    (2..=LONGEST_LABEL).contains(&n) && text.starts_with(char::is_alphabetic) && text.split_whitespace().count() <= 5
}

/// Whether a colon is a time's, as in `10:30`, rather than a label's.
fn is_time(before: &str, after: &str) -> bool {
    before.ends_with(|c: char| c.is_ascii_digit()) && after.starts_with(|c: char| c.is_ascii_digit())
}

/// The values the document labels, the first of each label: `Label: value`, `Label:` with its value on the next line,
/// and, for a label the reader `knows`, the value written after it or under it when it holds a digit, as an amount, a day
/// or a number does.
pub fn labelled(pages: &[Page], knows: &dyn Fn(&str) -> bool) -> Vec<Said> {
    let lines = lines(pages);
    let mut out: Vec<Said> = Vec::new();
    let mut seen = BTreeSet::new();
    let mut add = |label: &str, value: &str, at: At| {
        let value = value.trim();
        if value.is_empty() || value.chars().count() > LONGEST_VALUE || !seen.insert(squashed(label)) {
            return;
        }
        out.push(Said { label: label.trim().to_string(), value: value.to_string(), at });
    };
    let has_digit = |t: &str| t.chars().any(|c| c.is_ascii_digit());
    // Whether two cells stand in one row, with nothing but the row's own marks between them.
    let one_row = |a: &At, b: &At| a.page == b.page && pages.iter().find(|p| p.number == a.page).is_some_and(|p| !p.text[a.end.min(b.start)..b.start].contains(&'\n'));
    for (i, (line, at)) in lines.iter().enumerate() {
        // What's under a label is its value only where the label stands alone: under a table's heading are its rows.
        let in_a_row = i > 0 && one_row(&lines[i - 1].1, at);
        let next = lines.get(i + 1).filter(|(_, n)| n.page == at.page && (!in_a_row || one_row(at, n)));
        if let Some((label, rest)) = line.split_once(':').filter(|(l, r)| is_label(l.trim()) && !r.starts_with("//") && !is_time(l, r)) {
            if rest.trim().is_empty() {
                // The label stands alone, so its value is the line under it, unless that's a label too.
                if let Some((value, under)) = next.filter(|(v, _)| !v.contains(':')) {
                    add(label, value, *under);
                }
            } else {
                let value = rest.trim();
                let start = at.end - value.chars().count();
                add(label, value, At { page: at.page, start, end: at.end });
            }
            continue;
        }
        if is_label(line) && knows(line) {
            if let Some((value, under)) = next.filter(|(v, _)| has_digit(v) && !v.contains(':')) {
                add(line, value, *under);
            }
            continue;
        }
        let words: Vec<&str> = line.split_whitespace().collect();
        for n in (1..=4.min(words.len().saturating_sub(1))).rev() {
            let (label, value) = (words[..n].join(" "), words[n..].join(" "));
            let starts = value.chars().next().is_some_and(|c| c.is_ascii_digit() || matches!(c, '€' | '$' | '£' | '¥' | '-')) || words[n].chars().any(|c| c.is_ascii_digit()) || (words[n].len() == 3 && words[n].chars().all(|c| c.is_ascii_uppercase()) && has_digit(&value));
            if is_label(&label) && !has_digit(&label) && starts && knows(&label) {
                // The value as the line has it, however its spaces are written.
                let from = line.char_indices().filter(|(_, c)| !c.is_whitespace()).map(|(at, _)| at).find(|at| line[*at..].split_whitespace().count() == words.len() - n);
                if let Some(from) = from {
                    let start = at.start + line[..from].chars().count();
                    add(&label, &line[from..], At { page: at.page, start, end: at.end });
                }
                break;
            }
        }
    }
    // A heading over one row of values, such as `Beleg-Nr. | Belegdatum` over `8045765 | 09.05.2022`. More rows are a
    // table of goods, and an amount there is one good's, unless the heading splits what's to pay: `Netto | Brutto`.
    let mut rows: Vec<&[(String, At)]> = Vec::new();
    let mut from = 0;
    for i in 1..=lines.len() {
        if i == lines.len() || !one_row(&lines[i - 1].1, &lines[i].1) {
            rows.push(&lines[from..i]);
            from = i;
        }
    }
    let heads = |row: &[(String, At)]| row.len() > 1 && row.iter().all(|(cell, _)| !has_digit(cell) || cell.contains('%'));
    for (i, head) in rows.iter().enumerate().filter(|(_, row)| heads(row)) {
        let Some(under) = rows.get(i + 1).filter(|under| under.len() == head.len() && rows.get(i + 2).is_none_or(|after| after.len() != head.len() || heads(after))) else { continue };
        let none = BTreeSet::new();
        let sums = head.iter().any(|(cell, _)| concepts(cell, &none).contains("beforetax"));
        for ((label, _), (value, at)) in head.iter().zip(under.iter()) {
            if is_label(label) && knows(label) && has_digit(value) && (sums || !concepts(label, &none).contains("amount")) {
                add(label, value, *at);
            }
        }
    }
    // A letter says its day without a label: `Oberquell, 23.06.2023`, `Kaltenried, den 28. August 2026`, `vom 10.06.2022`.
    if knows("datum") && !out.iter().any(|s| concepts(&s.label, &BTreeSet::new()).contains("issued")) {
        let day = lines.iter().take(TOP_LINES).find_map(|(line, at)| {
            let words: Vec<(usize, &str)> = line.split_whitespace().map(|w| (w.as_ptr() as usize - line.as_ptr() as usize, w)).collect();
            (0..words.len()).filter(|i| has_digit(words[*i].1)).find_map(|i| {
                let before = i.checked_sub(1).map(|b| words[b].1);
                if before.is_some_and(|w| !w.ends_with(',') && !["vom", "den", "per", "dated"].contains(&w.to_lowercase().as_str())) {
                    return None;
                }
                [3, 1].iter().filter(|n| i + *n <= words.len()).find_map(|n| {
                    let last = words[i + n - 1];
                    let value = &line[words[i].0..last.0 + last.1.len()];
                    let start = at.start + line[..words[i].0].chars().count();
                    (day_in_words(value).is_some() || parse_date(value).is_ok()).then(|| (value.to_string(), At { page: at.page, start, end: start + value.chars().count() }))
                })
            })
        });
        if let Some((value, at)) = day {
            out.push(Said { label: "Datum".to_string(), value, at });
        }
    }
    out
}

/// How many of a document's first lines may say its day without a label.
const TOP_LINES: usize = 20;

/// A day with its month in words, in English or German: `4 June 2026`, `June 4, 2026`, `4. Juni 2026`, `04-Jun-26`.
pub fn day_in_words(text: &str) -> Option<String> {
    const MONTHS: [&[&str]; 12] = [
        &["january", "januar", "jan", "jaenner"],
        &["february", "februar", "feb"],
        &["march", "maerz", "mar", "mrz"],
        &["april", "apr"],
        &["may", "mai"],
        &["june", "juni", "jun"],
        &["july", "juli", "jul"],
        &["august", "aug"],
        &["september", "sept", "sep"],
        &["october", "oktober", "oct", "okt"],
        &["november", "nov"],
        &["december", "dezember", "dec", "dez"],
    ];
    let snaked = drop::snake(text);
    let parts: Vec<&str> = snaked.split('_').collect();
    let [a, b, c] = parts.as_slice() else { return None };
    let month = |w: &str| MONTHS.iter().position(|names| names.contains(&w)).map(|m| m + 1);
    let day = |w: &str| w.trim_end_matches("st").trim_end_matches("nd").trim_end_matches("rd").trim_end_matches("th").parse::<u32>().ok();
    let (day, month) = match (month(a), month(b)) {
        (None, Some(m)) => (day(a)?, m),
        (Some(m), None) => (day(b)?, m),
        _ => return None,
    };
    let year: u32 = match c.len() {
        4 => c.parse().ok()?,
        2 => 2000 + c.parse::<u32>().ok()?,
        _ => return None,
    };
    parse_date(&format!("{year:04}-{month:02}-{day:02}")).ok()
}

/// Whether the document writes decimals with a comma, as `1.240,00` does.
pub fn decimal_comma(pages: &[Page]) -> bool {
    let ends = |mark: char| -> usize {
        pages
            .iter()
            .map(|p| {
                p.text
                    .windows(4)
                    .enumerate()
                    .filter(|(i, w)| w[0].is_ascii_digit() && w[1] == mark && w[2].is_ascii_digit() && w[3].is_ascii_digit() && p.text.get(i + 4).is_none_or(|c| !c.is_ascii_digit() && *c != '.' && *c != ','))
                    .count()
            })
            .sum()
    };
    ends(',') > ends('.')
}

/// The one currency the document names, if it names only one.
pub fn only_currency(pages: &[Page]) -> Option<String> {
    let mut found = BTreeSet::new();
    for p in pages {
        let text: String = p.text.iter().collect();
        for (sign, code) in [("€", "EUR"), ("$", "USD"), ("£", "GBP"), ("¥", "JPY")] {
            if text.contains(sign) {
                found.insert(code.to_string());
            }
        }
        for word in text.split(|c: char| !c.is_ascii_alphabetic()) {
            if ["EUR", "USD", "GBP", "CHF", "JPY", "SEK", "NOK", "DKK", "PLN", "CZK", "CAD", "AUD"].contains(&word) {
                found.insert(word.to_string());
            }
        }
    }
    if found.len() == 1 { found.pop_first() } else { None }
}

/// Whether a number could be read two ways: one mark, with three digits after it, as `1.500` is.
pub fn unclear_number(text: &str) -> bool {
    let marks: Vec<usize> = text.char_indices().filter(|(_, c)| matches!(c, '.' | ',')).map(|(i, _)| i).collect();
    let [at] = marks.as_slice() else { return false };
    text[at + 1..].chars().take_while(char::is_ascii_digit).count() == 3
}

/// What a labelled value is, as a column of a file with one cell.
fn column(name: &str, said: &Said, reading: Reading<'_>) -> Column {
    let cell = Cell::Text(said.value.clone());
    let kind = if day_in_words(&said.value).is_some() { "date".to_string() } else { drop::kind_of(name, &[&cell], reading) };
    Column { name: name.to_string(), kind, filled: 1, distinct: 1, examples: vec![said.value.clone()], choices: vec![said.value.clone()], either: None, nothing: Vec::new() }
}

/// Words a firm's paper labels a value with, beyond those its spreadsheets head a column with: the word Sepia names it
/// by, and the others, each as `squashed` writes it.
const PAPER_WORDS: [(&str, &[&str]); 4] = [
    ("number", &["number", "no", "nr", "num", "ref", "reference", "nummer", "referenz", "zeichen", "beleg", "belegnr", "belegnummer"]),
    ("issued", &["date", "issued", "issuedate", "dated", "datum", "ausgestellt", "ausstellungsdatum", "belegdatum"]),
    ("due", &["payableby", "paymentdue", "payby", "zahlbarbis", "zahlbar", "faelligbis"]),
    ("amount", &["totaldue", "amountdue", "balancedue", "grandtotal", "totalamount", "endbetrag", "gesamtsumme", "zahlbetrag", "endsumme", "zuzahlen"]),
];

/// Words for an amount before tax, which is never what a paper comes to.
const BEFORE_TAX: [&str; 10] = ["net", "netto", "nettobetrag", "nettosumme", "nettowert", "subtotal", "zwischensumme", "warenwert", "nettototal", "netamount"];

/// What a German compound says once the start it shares with the paper's own name is off, where that's a word paper uses:
/// `Auftragssumme` on an `Auftragsbestätigung`, `Lieferdatum` on a `Lieferschein`. What's left of the name is a word too,
/// so `Liefernummer` isn't a `Lieferant`'s.
fn shares_a_start(label: &str, name: &str) -> Option<String> {
    let same: usize = label.chars().zip(name.chars()).take_while(|(a, b)| a == b).map(|(c, _)| c.len_utf8()).sum();
    let (rest, left) = (&label[same..], &name[same..]);
    let known = || PAPER_WORDS.iter().any(|(_, all)| all.contains(&rest)) || drop::meant(rest).is_some_and(|(_, whole)| whole);
    (same >= 6 && left.len() >= 5 && known()).then(|| rest.to_string())
}

/// What a label or a field's name says it holds: its own words without the type's, so `Invoice number` and
/// `Rechnungsnummer` on an invoice are its number, as the lists of words name it, in English or German.
pub fn concepts(name: &str, own: &BTreeSet<String>) -> BTreeSet<String> {
    let mut words: Vec<String> = drop::snake(name).split('_').filter(|w| !w.is_empty()).map(str::to_string).collect();
    // The type's own words say nothing of which of its fields it is.
    if words.iter().any(|w| BEFORE_TAX.contains(&w.as_str())) {
        return BTreeSet::from([words.concat(), "beforetax".to_string()]);
    }
    if words.len() > 1 {
        // `Angebots-Nr.` joins them with an s.
        let rest: Vec<String> = words.iter().filter(|w| !own.contains(*w) && !w.strip_suffix('s').is_some_and(|w| own.contains(w) || own.iter().any(|o| w.len() >= 6 && o.starts_with(w)))).cloned().collect();
        if !rest.is_empty() {
            words = rest;
        }
    }
    // A German compound starts with them: Rechnungsdatum, Auftragsnummer.
    if let [one] = words.as_slice() {
        let rest = own.iter().filter(|w| w.len() >= 4).filter_map(|w| one.strip_prefix(w.as_str())).map(|r| r.strip_prefix('s').unwrap_or(r)).find(|r| r.len() >= 2);
        if let Some(rest) = rest.map(str::to_string).or_else(|| own.iter().find_map(|w| shares_a_start(one, w))) {
            words = vec![rest];
        }
    }
    while words.len() > 1 && words.last().is_some_and(|w| ["on", "at", "am", "by", "bis", "date", "datum", "the", "in", "eur", "euro", "brutto"].contains(&w.as_str())) {
        words.pop();
    }
    let said = words.concat();
    let mut out = BTreeSet::from([said.clone()]);
    // The paper's own word before a value is its number, as in `Rechnung 658/2026`, or a kind of it: `Sammelrechnung`.
    if own.contains(&said) || own.iter().any(|w| w.len() >= 6 && said.ends_with(w.as_str())) {
        out.insert("number".to_string());
    }
    out.extend(PAPER_WORDS.iter().filter(|(_, all)| all.contains(&said.as_str())).map(|(key, _)| key.to_string()));
    if let Some((key, true)) = drop::meant(&words.join("_")) {
        out.insert(squashed(key));
    }
    out.extend(drop::kind_named(&said).map(squashed));
    out
}

/// The words a type goes by, as a label could start with them: its name, its aliases, and the same in the other
/// language.
pub fn own_words(ty: &str, t: &ObjectType) -> BTreeSet<String> {
    let mut out: BTreeSet<String> = std::iter::once(ty).chain(t.aliases.iter().map(String::as_str)).map(squashed).collect();
    for name in out.clone() {
        out.extend(drop::other_names(&name));
    }
    out
}

/// One input of a type's create action that a labelled value fills.
pub struct Fill {
    pub param: String,
    pub said: Said,
    /// The label says it's this field, rather than something close to it.
    pub named: bool,
}

/// The name of a labelled value that's no field's, such as an amount before tax. No field is called this.
const NOT_IT: &str = "-";

/// The inputs of a type's create action the labelled values fill, and how many values the document labels. A label that
/// says a field is matched to it first, and the rest go through the matching a spreadsheet's columns get.
pub fn fills(ontology: &Ontology, ty: &str, action_name: &str, said: &[Said], reading: Reading<'_>) -> Vec<Fill> {
    let Some(t) = ontology.object_types.get(ty) else { return Vec::new() };
    let Some(action) = t.actions.get(action_name) else { return Vec::new() };
    let own = own_words(ty, t);
    let fields: Vec<(&String, BTreeSet<String>)> = action.params.iter().map(|(p, _)| (p, field_concepts(ontology, t, action, p, &own))).collect();
    let mut said: Vec<Said> = said.to_vec();
    let mut columns: Vec<Column> = Vec::new();
    let mut named: BTreeMap<String, usize> = BTreeMap::new();
    for (i, s) in said.iter_mut().enumerate() {
        let label = concepts(&s.label, &own);
        // `Rechnung` alone may be its heading, and then what's under it isn't its number.
        let heading = label.iter().any(|w| own.contains(w)) && !s.value.split_whitespace().next().is_some_and(|w| w.chars().any(|c| c.is_ascii_digit()));
        // One field only: a label two fields answer to says neither.
        let mut hits = fields.iter().filter(|(_, words)| !words.is_disjoint(&label)).map(|(p, _)| (*p).clone());
        let hit = match (hits.next(), hits.next()) {
            (Some(p), None) if !heading => Some(p),
            _ => None,
        };
        // The first says it, but what a paper comes to stands under the amounts it's made of.
        let last_says = hit.as_ref().is_some_and(|p| action.params[p].ty == "money");
        let name = match hit {
            Some(p) if last_says || !named.contains_key(&p) => {
                if let Some(earlier) = named.insert(p.clone(), i) {
                    columns[earlier].name = NOT_IT.to_string();
                }
                p
            }
            _ if heading || label.contains("beforetax") => NOT_IT.to_string(),
            _ => s.label.clone(),
        };
        // A number ends where the words after it start: `AN-23-034 Oberquell, 23.06.2023`.
        if label.contains("number")
            && let Some((number, _)) = s.value.split_once(char::is_whitespace).filter(|(number, rest)| number.chars().any(|c| c.is_ascii_digit()) && rest.chars().any(char::is_alphabetic))
        {
            s.value = number.to_string();
            s.at.end = s.at.start + s.value.chars().count();
        }
        columns.push(column(&name, s, reading));
    }
    drop::fills(ontology, ty, action_name, &columns)
        .into_iter()
        .filter(|f| f.taken)
        .filter_map(|f| {
            let at = columns.iter().position(|c| c.name == f.column)?;
            Some(Fill { named: named.contains_key(&f.column) && f.column == f.field, param: f.field, said: said[at].clone() })
        })
        .collect()
}

fn field_concepts(ontology: &Ontology, t: &ObjectType, action: &Action, param: &str, own: &BTreeSet<String>) -> BTreeSet<String> {
    let mut out = concepts(param, own);
    let aliases = t.properties.get(param).map(|p| &p.aliases).or_else(|| t.links.get(param).map(|l| &l.aliases));
    for alias in aliases.into_iter().flatten() {
        out.extend(concepts(alias, own));
    }
    // A record is also called what it is: `Supplier: Northwind` names an order's supplier.
    let of = &action.params[param].ty;
    if let Some(to) = ontology.object_types.get(of) {
        for name in std::iter::once(of).chain(&to.aliases) {
            out.extend(concepts(name, &BTreeSet::new()));
        }
    }
    out
}

/// Whether a line of its own can be a label of this type's create action, or of any firm's paper.
pub fn knows(ontology: &Ontology, types: &[(String, String)]) -> impl Fn(&str) -> bool {
    let mut known: BTreeSet<String> = PAPER_WORDS.iter().flat_map(|(key, all)| std::iter::once(*key).chain(all.iter().copied())).filter(|w| w.len() > 3).map(str::to_string).collect();
    let mut own_of: Vec<BTreeSet<String>> = Vec::new();
    for (ty, action) in types {
        let Some(t) = ontology.object_types.get(ty) else { continue };
        let own = own_words(ty, t);
        if let Some(a) = t.actions.get(action) {
            for p in a.params.keys() {
                known.insert(squashed(p));
                known.extend(field_concepts(ontology, t, a, p, &own).into_iter().filter(|w| w.len() > 3));
            }
        }
        own_of.push(own);
    }
    move |label: &str| {
        drop::meant(label).is_some_and(|(_, whole)| whole) || known.contains(&squashed(label)) || own_of.iter().any(|own| concepts(label, own).iter().any(|c| known.contains(c)))
    }
}

/// How early in the document a line says it holds one of a type, such as `Rechnung Nr. 2026-0412`: the line's place, from
/// 0. A labelled value isn't a heading, so `Customer: Acme` doesn't make an invoice a customer.
pub fn heading(pages: &[Page], ty: &str, aliases: &[String]) -> Option<usize> {
    lines(pages)
        .iter()
        .take(HEADING_LINES)
        .position(|(line, _)| !line.contains(':') && line.split_whitespace().filter(|w| w.chars().any(char::is_alphabetic)).count() <= HEADING_WORDS && drop::named_for(line, ty, aliases))
}

/// The word a heading of the document names it by, such as `Rechnung` in `Rechnung Nr. 2026-0412`, when it's a kind of
/// paper the lists of words know.
pub fn says_it_is(pages: &[Page]) -> Option<String> {
    lines(pages)
        .iter()
        .take(HEADING_LINES)
        .filter(|(line, _)| !line.contains(':') && line.split_whitespace().count() <= HEADING_WORDS)
        .find_map(|(line, _)| line.split_whitespace().find(|w| drop::kind_named(&squashed(w)).is_some()).map(str::to_string))
}

/// What a document says of how secret it is, which only ever raises the level it's kept at.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mark {
    /// The highest of the model's levels it names, or names in German.
    pub level: Option<usize>,
    /// It may be marked with something that isn't clearly one of those levels: a word such as `Secret` or `Streng
    /// vertraulich`, or anything at all on a scan, where a stamp may not have been read.
    pub unclear: bool,
}

impl Mark {
    /// The same mark, on a document some of whose pages are scans, if they are.
    pub fn on_a_scan(self, scanned: bool) -> Self {
        Mark { unclear: self.unclear || scanned, ..self }
    }
}

/// How a document marks itself, in a short line of its own such as `Confidential`, `Classification: Restricted` or
/// `Vertraulich`, in a sentence about itself (`This document is confidential and ...`), or in its name. Words inside any
/// other sentence mark nothing.
pub fn marked(pages: &[Page], file: &str, levels: &[String]) -> Mark {
    const GERMAN: [(&str, &str); 3] = [("vertraulich", "confidential"), ("intern", "internal"), ("internen", "internal")];
    // Words that say a document is secret, whether or not the model has a level of that name.
    const SECRET: [&str; 17] = [
        "confidential", "vertraulich", "secret", "geheim", "restricted", "classified", "verschlusssache", "privileged", "proprietary", "sensitive", "confidentiel", "confidentielle", "confidencial",
        "confidenziale", "riservato", "vertrouwelijk", "poufne",
    ];
    // The same in scripts that can't be written in Latin letters, and as Russian and its neighbours write it.
    const SCRIPTS: [&str; 8] = ["机密", "機密", "秘密", "绝密", "保密", "社外秘", "대외비", "기밀"];
    const ARABIC: [&str; 2] = ["سري", "سرية"];
    let elsewhere = |line: &str| {
        let words = line.split_whitespace().count();
        words <= MARK_WORDS && line.chars().count() <= LONGEST_LABEL && (SCRIPTS.iter().any(|s| line.contains(s)) || line.split_whitespace().any(|w| ARABIC.contains(&w)))
    };
    // Words that say it's more secret than the level beside them.
    const MORE: [&str; 6] = ["strictly", "highly", "most", "top", "streng", "strengstens"];
    const ITSELF: [&str; 7] = ["this_document", "this_file", "dieses_dokument", "dieses_schreiben", "diese_unterlage", "diese_unterlagen", "diese_datei"];
    let read = |line: &str| -> Mark {
        if elsewhere(line) {
            return Mark { level: None, unclear: true };
        }
        let line = drop::snake(line);
        let words: Vec<&str> = line.split('_').filter(|w| !w.is_empty()).collect();
        let slavic = words.iter().any(|w| w.starts_with("konfiden") || *w == "sekretno");
        let secret = slavic || words.iter().any(|w| SECRET.contains(w));
        if words.is_empty() || words.len() > MARK_WORDS && !(secret && ITSELF.iter().any(|s| line.contains(s))) {
            return Mark::default();
        }
        // The lowest level raises nothing, so naming it says nothing.
        let at = |name: &str| levels.iter().position(|l| squashed(l) == name);
        let level = words.iter().filter_map(|w| at(w).or_else(|| GERMAN.iter().find(|(said, _)| said == w).and_then(|(_, level)| at(level)))).filter(|i| *i > 0).max();
        let clear = words.iter().filter(|w| SECRET.contains(w)).all(|w| at(w).is_some() || GERMAN.iter().any(|(said, level)| said == w && at(level).is_some()));
        Mark { level, unclear: secret && (!clear || slavic || words.iter().any(|w| MORE.contains(w))) }
    };
    let stem = file.rsplit_once('.').map(|(s, _)| s).unwrap_or(file);
    let unread = !pages.iter().any(|p| p.text.iter().any(|c| !c.is_whitespace()));
    lines(pages).iter().map(|(line, _)| read(line)).chain([read(stem)]).fold(Mark { level: None, unclear: unread }, |a, b| Mark { level: a.level.max(b.level), unclear: a.unclear || b.unclear })
}

/// The longest value of text a model may fill a field with, in characters.
const LONGEST_TEXT: usize = 4000;

/// A labelled value as a value of an input's kind, and whether it could be read another way.
pub fn value_said(text: &str, ty: &str, values: &[String], reading: Reading<'_>, currency: Option<&str>) -> Option<(Value, bool)> {
    if let Some(day) = day_in_words(text) {
        match ty {
            "date" => return Some((json!(day), false)),
            "timestamp" => return Some((json!(format!("{day}T00:00:00Z")), false)),
            _ => {}
        }
    }
    let cell = Cell::Text(text.to_string());
    let unclear = matches!(ty, "integer" | "decimal" | "money") && unclear_number(text);
    match value_of(&cell, ty, values, reading) {
        Ok(Some(v)) => Some((v, unclear)),
        // A value of a list said in other words, or an amount whose currency is only said elsewhere, is for a person to check.
        _ if ty == "enum" => drop::value_meant(text, values).map(|v| (json!(v), true)),
        _ if ty == "money" && currency.is_some() => value_of(&cell, ty, values, Reading { currency, ..reading }).ok().flatten().map(|v| (v, true)),
        _ => None,
    }
}

/// A value a model gave, as a value of the input's kind, or nothing when it isn't one.
pub fn value_given(given: &Value, ty: &str, values: &[String], currency: Option<&str>) -> Option<Value> {
    let cell = match given {
        Value::Number(n) if !matches!(ty, "date" | "timestamp" | "money" | "enum") => Cell::Number(n.as_f64()?),
        Value::Number(n) => Cell::Text(n.to_string()),
        Value::Bool(b) => Cell::Bool(*b),
        Value::Object(m) if ty == "money" => {
            let amount = m.get("amount").and_then(|a| a.as_str().map(str::to_string).or_else(|| a.as_f64().map(|n| n.to_string())))?;
            Cell::Text(format!("{amount} {}", m.get("currency").and_then(Value::as_str).unwrap_or_default()))
        }
        Value::String(s) => Cell::Text(s.trim().to_string()),
        _ => return None,
    };
    if matches!(ty, "string" | "text") {
        let text = cell.text();
        let most = if ty == "string" { LONGEST_TEXT / 8 } else { LONGEST_TEXT };
        return (!text.is_empty() && text.chars().count() <= most && !text.chars().any(|c| c.is_control() && c != '\n')).then(|| json!(text));
    }
    value_said(&cell.text(), ty, values, Reading { currency, ..Reading::default() }, currency).map(|(v, _)| v).or_else(|| value_of(&cell, ty, values, Reading::default()).ok().flatten())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn page(text: &str) -> Vec<Page> {
        vec![Page { number: 1, text: text.chars().collect() }]
    }

    #[test]
    fn a_page_is_put_back_together_from_passages_that_overlap() {
        let chunks = json!([
            { "chunk_index": 0, "page": 1, "char_start": 0, "char_end": 9, "text": "One two t" },
            { "chunk_index": 1, "page": 1, "char_start": 4, "char_end": 13, "text": "two three" },
            { "chunk_index": 2, "page": 2, "char_start": 0, "char_end": 4, "text": "Four" }
        ]);
        let passages = passages(&chunks);
        let pages = pages(&passages);
        let text = |i: usize| pages[i].text.iter().collect::<String>();
        assert_eq!((pages.len(), text(0).as_str(), text(1).as_str()), (2, "One two three", "Four"));
        // The words are found in the passage that holds all of them.
        assert_eq!(passage_at(&passages, At { page: 1, start: 8, end: 13 }), Some((1, 4, 9)));
        assert_eq!(words_in(&passages[1], "two\n three"), Some(At { page: 1, start: 4, end: 13 }));
        assert_eq!(words_in(&passages[1], "one"), None);
    }

    #[test]
    fn labelled_values_are_found_after_a_colon_after_a_known_label_and_under_one() {
        let pages = page("Rechnung\nInvoice number: NW-0412\nDue date 18 June 2026\nTotal due €1,240.00\nContact:\nKim Berg\nSee https://example.org\nWe met at 10:30 today");
        let knows = |l: &str| ["duedate", "totaldue"].contains(&squashed(l).as_str());
        let said = labelled(&pages, &knows);
        let pairs: Vec<(&str, &str)> = said.iter().map(|s| (s.label.as_str(), s.value.as_str())).collect();
        assert_eq!(pairs, [("Invoice number", "NW-0412"), ("Due date", "18 June 2026"), ("Total due", "€1,240.00"), ("Contact", "Kim Berg")]);
        for s in &said {
            assert_eq!(pages[0].text[s.at.start..s.at.end].iter().collect::<String>(), s.value);
        }
    }

    #[test]
    fn a_papers_number_day_and_total_are_found_however_its_laid_out() {
        let ontology = sepia_ontology::compile_full(&sepia_ontology::Inputs {
            ontology: r#"language: "0.2"
levels: [internal]
object_types:
  Invoice:
    meaning: "A bill."
    aliases: [Rechnung]
    title: number
    properties:
      number: { type: string, required: true, meaning: "Its number." }
      issued_on: { type: date, meaning: "The day it was written." }
      total: { type: money, meaning: "What it comes to." }
    actions:
      add:
        target: none
        meaning: "Add one."
        use_when: "There's a new one."
        context: []
        undo: irreversible
        params:
          number: { type: string, required: true, meaning: "Its number." }
          issued_on: { type: date, meaning: "The day it was written." }
          total: { type: money, meaning: "What it comes to." }
        effects:
          - create: Invoice
            set: { number: params.number, issued_on: params.issued_on, total: params.total }
    security:
      read: { level: internal }
      actions:
        add: { run: { level: internal }, eyes: 0 }
"#
            .to_string(),
            ..Default::default()
        })
        .map_err(|no| format!("{:?}", no.errors))
        .unwrap()
        .ontology;
        let types = [("Invoice".to_string(), "add".to_string())];
        let read = |text: &str| -> Vec<String> {
            let said = labelled(&page(text), &knows(&ontology, &types));
            let mut out: Vec<String> = fills(&ontology, "Invoice", "add", &said, Reading { decimal_comma: true, currency: Some("EUR"), ..Reading::default() }).iter().map(|f| format!("{} {}", f.param, f.said.value)).collect();
            out.sort();
            out
        };
        // The total is what's to pay, never what it is before tax, or the first good's.
        assert_eq!(
            read("Rechnungs-Nr.\n2026031\nDatum\n03.06.2026\nArtikel | Menge | Betrag\nBlech | 2 | 60,00\nRohr | 1 | 40,00\nNetto | 100,00\n19 % MwSt. | 19,00\nRechnungsbetrag | 119,00 EUR"),
            ["issued_on 03.06.2026", "number 2026031", "total 119,00 EUR"]
        );
        assert_eq!(read("Rechnung 658/2026\nKaltenried, den 28. August 2026\nWarenwert | 100,00\nEndbetrag in Euro | 119,00"), ["issued_on 28. August 2026", "number 658/2026", "total 119,00"]);
        assert_eq!(read("Sammelrechnung 202206817 per 10.06.2022\nZwischensumme | 100,00"), ["issued_on 10.06.2022", "number 202206817"]);
        assert_eq!(read("Rechnung Nr. 2023031 Oberquell, 31.10.2023\nZu zahlen | € 119,00"), ["issued_on 31.10.2023", "number 2023031", "total € 119,00"]);
        assert_eq!(read("Rechnung\nBauvorhaben Geländer, Gartenstr. 5\nBeleg\nVZ-24/582"), ["number VZ-24/582"]);
        assert_eq!(read("Beleg-Nr. | Belegdatum\n8045765 | 09.05.2022\nArtikel | Preis\nNetto | Brutto EUR\n100,00 | 119,00"), ["issued_on 09.05.2022", "number 8045765", "total 119,00"]);
        assert_eq!(read("Beleg-Nr. | Belegdatum | Seite\n8045765 | 09.05.2022 | 1 von 1\nGesamt | 119,00"), ["issued_on 09.05.2022", "number 8045765", "total 119,00"]);
    }

    #[test]
    fn a_compound_says_what_it_does_on_the_paper_whose_name_it_shares() {
        let own = |names: &[&str]| names.iter().map(|n| squashed(n)).collect::<BTreeSet<String>>();
        let says = |label: &str, name: &str, what: &str| concepts(label, &own(&[name])).contains(what);
        assert!(says("Auftrags-Nr.", "Auftragsbestätigung", "number") && says("Auftragssumme", "Auftragsbestätigung", "amount"));
        assert!(says("Lieferdatum", "Lieferschein", "issued"));
        // Somebody else's number stays theirs.
        assert!(!says("Liefernummer", "Lieferant", "number") && !says("Auftragsnummer", "Auftraggeber", "number"));
        assert!(!says("Auftraggeber", "Auftragsbestätigung", "geber"));
    }

    #[test]
    fn a_tables_cells_are_read_as_lines_of_their_own() {
        let pages = page("Invoice number: | NW-0412\nDue date | 18 June 2026\nPos | Item | Confidential\nA|B stays whole");
        let said = labelled(&pages, &|l: &str| squashed(l) == "duedate");
        let pairs: Vec<(&str, &str)> = said.iter().map(|s| (s.label.as_str(), s.value.as_str())).collect();
        assert_eq!(pairs, [("Invoice number", "NW-0412"), ("Due date", "18 June 2026")]);
        for s in &said {
            assert_eq!(pages[0].text[s.at.start..s.at.end].iter().collect::<String>(), s.value);
        }
        assert_eq!(marked(&pages, "a.pdf", &["public", "internal", "confidential"].map(str::to_string)), Mark { level: Some(2), unclear: false });
        assert!(line_texts(&pages).iter().any(|(l, _)| l == "A|B stays whole"));
    }

    #[test]
    fn days_are_read_with_their_month_in_words_in_both_languages() {
        for (said, day) in [("4 June 2026", "2026-06-04"), ("June 4, 2026", "2026-06-04"), ("4. Juni 2026", "2026-06-04"), ("1. März 2026", "2026-03-01"), ("04-Dez-26", "2026-12-04"), ("3rd May 2026", "2026-05-03")] {
            assert_eq!(day_in_words(said).as_deref(), Some(day), "{said}");
        }
        assert_eq!(day_in_words("31 June 2026"), None);
        assert_eq!(day_in_words("within 30 days"), None);
    }

    #[test]
    fn a_document_marks_itself_in_a_line_of_its_own_and_never_in_someone_elses_sentence() {
        let levels: Vec<String> = ["public", "internal", "confidential", "restricted"].map(str::to_string).to_vec();
        let of = |text: &str, file: &str| {
            let mark = marked(&page(text), file, &levels);
            (mark.level, mark.unclear)
        };
        assert_eq!(of("Invoice\nConfidential", "a.pdf"), (Some(2), false));
        assert_eq!(of("Classification: Restricted", "a.pdf"), (Some(3), false));
        assert_eq!(of("Offer", "Vertraulich_Angebot.pdf"), (Some(2), false));
        assert_eq!(of("Nur für den internen Gebrauch", "a.pdf"), (Some(1), false));
        assert_eq!(of("This document is confidential and meant only for whoever it is addressed to.", "a.pdf"), (Some(2), false));
        assert_eq!(of("Both sides keep what they learn of each other confidential for two years.", "a.pdf"), (None, false));
        assert_eq!(of("Public", "a.pdf"), (None, false), "naming the lowest level never lowers it");
        // One that isn't clearly a level of the firm's says so, rather than being taken for the nearest.
        assert_eq!(of("Streng vertraulich\nAngebot", "a.pdf"), (Some(2), true));
        assert_eq!(of("Offer\nTop secret", "a.pdf"), (None, true));
        let own: Vec<String> = ["open", "team", "board"].map(str::to_string).to_vec();
        assert_eq!(marked(&page("Confidential"), "a.pdf", &own), Mark { level: None, unclear: true });
        // A scan, with no text, can't be checked for one.
        assert!(marked(&[], "Scan.pdf", &levels).unclear);
        // A mark in another script isn't one of the firm's levels, so it's unclear and never missed.
        for line in ["机密", "社外秘", "Строго конфиденциально", "Секретно", "سري", "대외비"] {
            assert!(marked(&page(line), "a.pdf", &levels).unclear, "{line}");
        }
        assert!(!marked(&page("Компания Щукина"), "a.pdf", &levels).unclear && !marked(&page("压缩机"), "a.pdf", &levels).unclear);
    }

    #[test]
    fn a_number_with_one_mark_and_three_digits_is_unclear() {
        assert!(unclear_number("1.500") && unclear_number("EUR 1,500"));
        assert!(!unclear_number("1,500.00") && !unclear_number("1500.25") && !unclear_number("1500"));
        assert!(decimal_comma(&page("Netto 1.042,02\nBrutto 1.240,00")) && !decimal_comma(&page("Total 1,240.00")));
    }
}
