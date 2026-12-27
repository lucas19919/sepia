//! Reading a firm's own spreadsheets for an import: a CSV, or a sheet of an XLSX, as a header row
//! and the rows under it. Nothing here knows what the columns mean; `import` maps them to an action's parameters.
//!
//! A CSV may be UTF-8, with or without its mark, UTF-16 as Excel saves "Unicode text", or one of the older encodings
//! (`text::decode`), and its columns may be split by commas, semicolons, tabs or upright bars, whichever splits its lines
//! into the same number most often. Rows above the headers, such as a report's title, are passed over, and a file that
//! starts with its records has no headers. What Sepia worked out is said, and the person can say otherwise.
//!
//! An XLSX is
//! a zip of XML parts: its workbook names the sheets, its shared strings hold the text, and each sheet holds its cells.
//! It's read here without a spreadsheet library: a zip's central directory, deflate (`flate2`), and a small XML reader
//! that knows only the five named entities and character references, so a file can't make it fetch or expand anything.
//! Every part read is capped, so a small file can't unpack into a large one.

use std::collections::HashMap;
use std::io::Read;

/// The most rows an import reads, not counting the header. More than this in one file is said before anything is made.
pub const MOST_ROWS: usize = 50_000;

/// The most columns a row may have.
pub const MOST_COLUMNS: usize = 200;

/// The most bytes one part of an XLSX may unpack to.
const MOST_UNPACKED: u64 = 100 * 1024 * 1024;

/// One cell as the file holds it. A CSV holds only text; an XLSX also numbers and yes-or-no values.
#[derive(Clone, Debug, PartialEq)]
pub enum Cell {
    Empty,
    Text(String),
    Number(f64),
    Bool(bool),
}

impl Cell {
    pub fn is_empty(&self) -> bool {
        match self {
            Cell::Empty => true,
            Cell::Text(t) => t.trim().is_empty(),
            _ => false,
        }
    }

    /// The cell as text, as a person would read it: a whole number without a decimal point.
    pub fn text(&self) -> String {
        match self {
            Cell::Empty => String::new(),
            Cell::Text(t) => t.trim().to_string(),
            Cell::Number(n) if n.fract() == 0.0 && n.abs() < 1e15 => format!("{}", *n as i64),
            Cell::Number(n) => format!("{n}"),
            Cell::Bool(b) => b.to_string(),
        }
    }
}

/// How the person says a file is to be read, where they say so. What they don't say, Sepia works out.
#[derive(Clone, Copy, Debug, Default)]
pub struct How<'a> {
    /// An XLSX's sheet. Its first, if not said.
    pub sheet: Option<&'a str>,
    /// A CSV's encoding, as `text::decode` names it.
    pub encoding: Option<&'a str>,
    /// The row that holds the headers, counted from 1 in the file, or 0 for none.
    pub header_row: Option<usize>,
}

/// The most stray quotes a CSV may have before it isn't read: past this, its quotes can't be told from its text.
const MOST_STRAYS: usize = 100;

/// How many of a file's first rows the person is shown, to say which holds the headers.
const FIRST_ROWS: usize = 8;

/// How many of a file's first rows its headers are looked for among.
const HEADER_WITHIN: usize = 25;

/// A file read for an import.
#[derive(Debug, Default)]
pub struct Table {
    /// `csv` or `xlsx`.
    pub kind: &'static str,
    /// The sheets an XLSX has, in its order. Empty for a CSV.
    pub sheets: Vec<String>,
    /// The sheet read.
    pub sheet: Option<String>,
    /// What split a CSV's columns.
    pub delimiter: Option<char>,
    /// Each column's name, from the header row: a blank one is called by its place, and a repeated one gets its place
    /// after it, so each is unique.
    pub headers: Vec<String>,
    /// Each row under the header that holds anything, with its row number in the file, counted from 1.
    pub rows: Vec<(usize, Vec<Cell>)>,
    /// Whether there were more rows than [`MOST_ROWS`], and how many there are in all.
    pub more: bool,
    pub total: usize,
    /// The row the headers were read from, counted from 1 in the file, or 0 when the file has none.
    pub header_row: usize,
    /// Whether it isn't simply the file's first row, so it's worth saying.
    pub header_found: bool,
    /// The file's first rows that hold anything, each with its row number, for the person to say which are the headers.
    pub first_rows: Vec<(usize, Vec<String>)>,
    /// What a CSV was decoded from, what that's called, and the likeliest readings when it isn't certain.
    pub encoding: Option<&'static str>,
    pub encoding_called: Option<&'static str>,
    pub encodings: Vec<crate::text::Reading>,
    /// The rows with a quote that's never closed, read as part of the text.
    pub quotes: Vec<usize>,
    /// The last row, left out because it adds up the ones above it.
    pub total_row: Option<usize>,
    /// The rows with characters left out that nobody can see or the store can't hold, such as a NUL.
    pub hidden: Vec<usize>,
    /// Whether an XLSX counts its dates from 1904, as old Mac Excel did.
    pub from_1904: bool,
}

/// What's said of a file with nothing in it.
pub const EMPTY: &str = "This file is empty. Check it's the right one, and that it was saved with its rows.";

/// Reads a file given for an import. `name` is only used to tell an old binary `.xls` from the rest.
pub fn read(name: &str, bytes: &[u8], how: &How<'_>) -> Result<Table, String> {
    if bytes.iter().all(u8::is_ascii_whitespace) {
        return Err(EMPTY.to_string());
    }
    if bytes.starts_with(&[0xD0, 0xCF, 0x11, 0xE0]) {
        return Err("This is an old Excel file (.xls), which Sepia doesn't read. Save it from Excel as .xlsx or .csv, and import that.".to_string());
    }
    if bytes.starts_with(b"PK\x03\x04") || bytes.starts_with(b"PK\x05\x06") {
        return xlsx(bytes, how);
    }
    if name.to_lowercase().ends_with(".xlsx") {
        return Err("This file is called .xlsx but isn't one. Save it from your spreadsheet again as .xlsx or .csv.".to_string());
    }
    // A stray NUL or two is a damaged cell, which is cleaned. More of what text never holds is another kind of file.
    let head = &bytes[..bytes.len().min(4096)];
    let wide = crate::text::is_wide(head);
    let odd = head.iter().filter(|b| **b < 0x20 && !matches!(**b, b'\t' | b'\n' | b'\r' | 0x0C)).count();
    if odd > 2 && odd * 50 > head.len() && !wide {
        return Err("This isn't a CSV or an XLSX. Save it from your spreadsheet as .csv or .xlsx, and import that.".to_string());
    }
    let decoded = crate::text::decode(bytes, how.encoding)?;
    let mut table = csv(&decoded.text, how)?;
    table.encoding = Some(decoded.encoding);
    table.encoding_called = Some(decoded.called);
    table.encodings = decoded.others;
    Ok(table)
}

/// Takes the characters nobody can see, and those the store can't hold, out of each cell, and says in which rows.
fn clean(grid: &mut [(usize, Vec<Cell>)]) -> Vec<usize> {
    let mut hidden = Vec::new();
    for (line, cells) in grid {
        let mut any = false;
        for cell in cells {
            if let Cell::Text(t) = cell {
                let (kept, left_out) = crate::text::cleaned(t);
                any |= left_out;
                *t = kept;
            }
        }
        if any {
            hidden.push(*line);
        }
    }
    hidden
}

/// Whether text is what a record holds rather than what a column is called: an email, a web address, a date or a number
/// that isn't a year.
fn is_a_value(cell: &Cell) -> bool {
    match cell {
        Cell::Empty => false,
        Cell::Bool(_) => true,
        Cell::Number(n) => !(1900.0..=2100.0).contains(n),
        Cell::Text(t) => {
            let t = t.trim();
            let digits = t.chars().filter(char::is_ascii_digit).count();
            let marks = t.chars().filter(|c| matches!(c, '.' | ',' | '-' | '/' | ':' | '+' | '(' | ')' | ' ' | '€' | '$' | '£')).count();
            let numeric = digits > 0 && digits + marks == t.chars().count();
            let email = t.split_once('@').is_some_and(|(name, host)| !name.is_empty() && host.contains('.') && !t.contains(' '));
            let web = t.starts_with("http://") || t.starts_with("https://") || (t.starts_with("www.") && t.len() > 4);
            email || web || (numeric && !(t.len() == 4 && t.parse::<u32>().is_ok_and(|n| (1900..=2100).contains(&n))))
        }
    }
}

/// Which of a file's rows holds its headers, as its place among them, or none when the first is a record already.
///
/// The headers are the first row about as wide as the rows under it, since a report's title, its date and who made it
/// fill only a cell or two. A row that holds what records hold, such as an email or an amount, isn't one of headers, and
/// nor is one with a value its own column has again.
fn find_headers(grid: &[(usize, Vec<Cell>)]) -> Option<usize> {
    let filled = |cells: &[Cell]| cells.iter().filter(|c| !c.is_empty()).count();
    // How many cells the rows mostly fill, from those past any title.
    let mut counts: Vec<usize> = grid.iter().take(4 * HEADER_WITHIN).map(|(_, c)| filled(c)).collect();
    if counts.len() > 6 {
        counts.drain(..3);
    }
    counts.sort_unstable();
    let usual = counts.get(counts.len() / 2).copied().unwrap_or(0);
    let mut at = 0;
    while at + 1 < grid.len().min(HEADER_WITHIN) {
        let n = filled(&grid[at].1);
        // Under two cells in a file of two columns, it's a title only when a blank row sets it apart.
        let apart = grid[at + 1].0 > grid[at].0 + 1;
        if n * 2 < usual || (n == 1 && usual == 2 && apart) {
            at += 1;
        } else {
            break;
        }
    }
    let row = &grid[at].1;
    let under = &grid[at + 1..grid.len().min(at + 1 + 4 * HEADER_WITHIN)];
    if under.is_empty() {
        return Some(at);
    }
    let holds_a_value = row.iter().enumerate().any(|(i, c)| {
        is_a_value(c) && under.iter().filter_map(|(_, r)| r.get(i)).filter(|c| !c.is_empty()).take(10).filter(|c| is_a_value(c)).count() > 0
    });
    let again = row.iter().enumerate().any(|(i, c)| {
        let said = c.text();
        said.chars().count() > 1 && under.iter().any(|(_, r)| r.get(i).is_some_and(|c| c.text() == said) && r != row)
    });
    if holds_a_value || again { None } else { Some(at) }
}

/// The table made of a file's rows: its headers, found or as the person says, and the rows under them, leaving out rows
/// that hold nothing.
fn table(kind: &'static str, mut grid: Vec<(usize, Vec<Cell>)>, how: &How<'_>) -> Result<Table, String> {
    grid.retain(|(_, cells)| cells.iter().any(|c| !c.is_empty()));
    if grid.is_empty() {
        return Err(format!("This {} holds nothing. Check it's the right file, with a header row and a row for each record.", if kind == "csv" { "file" } else { "sheet" }));
    }
    let hidden = clean(&mut grid);
    let first_rows: Vec<(usize, Vec<String>)> = grid.iter().take(FIRST_ROWS).map(|(line, cells)| (*line, cells.iter().take(6).map(|c| c.text().chars().take(40).collect()).collect())).collect();
    let first = grid[0].0;
    let at = match how.header_row {
        Some(0) => None,
        Some(row) => Some(grid.iter().position(|(line, _)| *line == row).ok_or_else(|| format!("Row {row} of the file holds nothing, so it can't be the headers. Give the row that names the columns, or 0 if none does."))?),
        None => find_headers(&grid),
    };
    let (header_row, header) = match at {
        Some(at) => {
            let mut above = grid.split_off(at);
            std::mem::swap(&mut above, &mut grid);
            let (line, cells) = grid.remove(0);
            (line, cells)
        }
        None => (0, Vec::new()),
    };
    // Cells no row fills to the right, as a spreadsheet leaves when a column was cleared, aren't columns.
    let last = |cells: &[Cell]| cells.iter().rposition(|c| !c.is_empty()).map_or(0, |i| i + 1);
    let width = grid.iter().map(|(_, c)| last(c)).chain([last(&header)]).max().unwrap_or(0);
    if width > MOST_COLUMNS {
        return Err(format!("This file has {width} columns, and an import takes at most {MOST_COLUMNS}. Leave out the columns that aren't imported."));
    }
    let mut headers: Vec<String> = Vec::with_capacity(width);
    for i in 0..width {
        // A header written over two lines is one name.
        let given = header.get(i).map(Cell::text).unwrap_or_default().split_whitespace().collect::<Vec<_>>().join(" ");
        let base = if given.is_empty() { format!("Column {}", i + 1) } else { given };
        let mut name = base.clone();
        let mut n = 2;
        while headers.contains(&name) {
            name = format!("{base} ({n})");
            n += 1;
        }
        headers.push(name);
    }
    let total = grid.len();
    grid.truncate(MOST_ROWS);
    for (_, cells) in &mut grid {
        cells.resize(width, Cell::Empty);
    }
    Ok(Table { kind, headers, rows: grid, more: total > MOST_ROWS, total, header_row, header_found: header_row != first, first_rows, hidden, ..Table::default() })
}

// --- CSV ------------------------------------------------------------------------------------------------------------

/// What may split a CSV's columns, the commonest first.
const DELIMITERS: [char; 4] = [',', ';', '\t', '|'];

/// Excel's own first line, `sep=;`, which says what splits the columns, and where the rest starts.
fn said_delimiter(text: &str) -> Option<(char, usize)> {
    let end = text.find('\n').map_or(text.len(), |i| i + 1);
    let line = text[..end].trim_matches(['\r', '\n', '"', ' ']);
    let given = line.get(..4).filter(|s| s.eq_ignore_ascii_case("sep=")).map(|_| &line[4..])?;
    let mut chars = given.chars();
    let split = chars.next().unwrap_or('\t');
    (split.is_ascii() && chars.next().is_none()).then_some((split, end))
}

/// The delimiter that splits the file's first lines into the same number of columns most often, outside quotes, and
/// among equals into the most.
fn delimiter(text: &str) -> char {
    let mut counts: Vec<[usize; 4]> = Vec::new();
    for line in text.split(['\n', '\r']).filter(|l| !l.trim().is_empty()).take(60) {
        let mut found = [0; 4];
        let mut quoted = false;
        for c in line.chars() {
            if c == '"' {
                quoted = !quoted;
            } else if !quoted && let Some(d) = DELIMITERS.iter().position(|d| *d == c) {
                found[d] += 1;
            }
        }
        counts.push(found);
    }
    let mut best = (0, 0, ',');
    for (d, split) in DELIMITERS.iter().enumerate() {
        for n in counts.iter().map(|c| c[d]).filter(|n| *n > 0) {
            let lines = counts.iter().filter(|c| c[d] == n).count();
            if (lines, n) > (best.0, best.1) {
                best = (lines, n, *split);
            }
        }
    }
    best.2
}

/// A CSV's rows, as RFC 4180 writes it: a field in quotes may hold the delimiter, line breaks and doubled quotes. Also
/// says which rows have a quote that's never closed.
///
/// A quote is a stray one when the next quote after it on a later line doesn't end a field, or there's none. It's then
/// part of the text, such as an inch mark, and the row goes on from there.
fn split_rows(text: &str, split: char) -> (Vec<(usize, Vec<Cell>)>, Vec<usize>) {
    let split = split as u8;
    let bytes = text.as_bytes();
    let mut grid: Vec<(usize, Vec<Cell>)> = Vec::new();
    let mut strays: Vec<usize> = Vec::new();
    let mut row: Vec<Cell> = Vec::new();
    let (mut at, mut line) = (0usize, 1usize);
    let mut row_line = 1usize;
    let mut stray_at = usize::MAX;
    loop {
        // One field, from where it starts.
        let mut start = at;
        while start < bytes.len() && bytes[start] == b' ' {
            start += 1;
        }
        let mut quoted: Option<(String, usize, usize)> = None;
        if bytes.get(start) == Some(&b'"') && stray_at != start {
            let mut value = String::new();
            let (mut i, mut lines) = (start + 1, 0);
            let mut from = i;
            loop {
                match bytes.get(i) {
                    None => {
                        strays.push(row_line);
                        stray_at = start;
                        break;
                    }
                    Some(b'"') if bytes.get(i + 1) == Some(&b'"') => {
                        value.push_str(&text[from..=i]);
                        i += 2;
                        from = i;
                    }
                    Some(b'"') => {
                        value.push_str(&text[from..i]);
                        i += 1;
                        while bytes.get(i) == Some(&b' ') {
                            i += 1;
                        }
                        let ends = bytes.get(i).is_none_or(|b| *b == split || *b == b'\n' || *b == b'\r');
                        if ends {
                            quoted = Some((value, i, lines));
                        } else {
                            // `"Big" Bob` is text with quotes in it. Over a line break, the first quote was never closed.
                            if lines > 0 {
                                strays.push(row_line);
                            }
                            stray_at = start;
                        }
                        break;
                    }
                    Some(b) => {
                        if *b == b'\n' {
                            lines += 1;
                        }
                        i += 1;
                    }
                }
            }
        }
        let value = match quoted {
            Some((value, end, lines)) => {
                at = end;
                line += lines;
                value.replace('\r', "")
            }
            None => {
                let end = bytes[at..].iter().position(|b| *b == split || *b == b'\n' || *b == b'\r').map_or(bytes.len(), |i| at + i);
                let value = text[at..end].trim().to_string();
                at = end;
                value
            }
        };
        let end_of_file = at >= bytes.len();
        if !(end_of_file && row.is_empty() && value.is_empty()) {
            row.push(if value.is_empty() { Cell::Empty } else { Cell::Text(value) });
        }
        match bytes.get(at) {
            Some(b) if *b == split => {
                at += 1;
                if at >= bytes.len() {
                    row.push(Cell::Empty);
                }
            }
            Some(b) => at += if *b == b'\r' && bytes.get(at + 1) == Some(&b'\n') { 2 } else { 1 },
            None => {}
        }
        let ended = at >= bytes.len() || matches!(bytes[at - 1], b'\n' | b'\r');
        if ended {
            if !row.is_empty() {
                grid.push((row_line, std::mem::take(&mut row)));
            }
            line += 1;
            row_line = line;
        }
        if at >= bytes.len() || strays.len() > MOST_STRAYS {
            break;
        }
    }
    strays.dedup();
    (grid, strays)
}

/// A CSV as a table.
pub fn csv(text: &str, how: &How<'_>) -> Result<Table, String> {
    let said = said_delimiter(text);
    let (split, from) = said.unwrap_or_else(|| (delimiter(text), 0));
    let (mut grid, mut quotes) = split_rows(&text[from..], split);
    if said.is_some() {
        // Rows are counted as the file has them, with Excel's own line as the first.
        grid.iter_mut().for_each(|(line, _)| *line += 1);
        quotes.iter_mut().for_each(|line| *line += 1);
    }
    // A stray quote is read as text only when its row still has the columns the others have.
    if !quotes.is_empty() {
        let mut widths: Vec<usize> = grid.iter().filter(|(line, _)| !quotes.contains(line)).map(|(_, c)| c.len()).collect();
        widths.sort_unstable();
        let usual = widths.get(widths.len() / 2).copied().unwrap_or(0);
        let torn = if quotes.len() > MOST_STRAYS { quotes.first() } else { quotes.iter().find(|q| grid.iter().any(|(line, c)| line == *q && c.len() != usual)) };
        if let Some(row) = torn {
            return Err(format!("A quote opened on row {row} is never closed. Check that row in the file, or save it again from your spreadsheet."));
        }
    }
    Ok(Table { delimiter: Some(split), quotes, ..table("csv", grid, how)? })
}

// --- XLSX -----------------------------------------------------------------------------------------------------------

fn u16_at(b: &[u8], at: usize) -> Option<usize> {
    Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?) as usize)
}

fn u32_at(b: &[u8], at: usize) -> Option<usize> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?) as usize)
}

/// A zip's entries by name: where each one's data starts, how it's stored, and its packed length.
struct Zip<'b> {
    bytes: &'b [u8],
    entries: HashMap<String, (usize, usize, usize)>,
}

const NOT_A_WORKBOOK: &str = "This XLSX couldn't be read: it isn't a whole workbook. Open it in your spreadsheet and save it again as .xlsx, or as .csv.";

impl<'b> Zip<'b> {
    fn open(bytes: &'b [u8]) -> Result<Self, String> {
        let bad = || NOT_A_WORKBOOK.to_string();
        // The end of the central directory is in the last 64 KB, after any comment.
        let from = bytes.len().saturating_sub(22 + 65_535);
        let end = (from..bytes.len().saturating_sub(21)).rev().find(|&i| bytes[i..].starts_with(&[0x50, 0x4B, 0x05, 0x06])).ok_or_else(bad)?;
        let count = u16_at(bytes, end + 10).ok_or_else(bad)?;
        let mut at = u32_at(bytes, end + 16).ok_or_else(bad)?;
        if count == 0xFFFF || at == 0xFFFF_FFFF {
            return Err("This XLSX is too large to import. Save the sheet as .csv, or split it into smaller files.".to_string());
        }
        let mut entries = HashMap::new();
        for _ in 0..count {
            if !bytes.get(at..).is_some_and(|b| b.starts_with(&[0x50, 0x4B, 0x01, 0x02])) {
                return Err(bad());
            }
            let flags = u16_at(bytes, at + 8).ok_or_else(bad)?;
            let method = u16_at(bytes, at + 10).ok_or_else(bad)?;
            let packed = u32_at(bytes, at + 20).ok_or_else(bad)?;
            let (name_len, extra_len, comment_len) = (u16_at(bytes, at + 28).ok_or_else(bad)?, u16_at(bytes, at + 30).ok_or_else(bad)?, u16_at(bytes, at + 32).ok_or_else(bad)?);
            let local = u32_at(bytes, at + 42).ok_or_else(bad)?;
            let name = String::from_utf8_lossy(bytes.get(at + 46..at + 46 + name_len).ok_or_else(bad)?).to_string();
            if flags & 1 == 1 {
                return Err("This XLSX is protected with a password. Open it in your spreadsheet, save it without one, and import that.".to_string());
            }
            if !bytes.get(local..).is_some_and(|b| b.starts_with(&[0x50, 0x4B, 0x03, 0x04])) {
                return Err(bad());
            }
            let data = local + 30 + u16_at(bytes, local + 26).ok_or_else(bad)? + u16_at(bytes, local + 28).ok_or_else(bad)?;
            entries.insert(name, (data, method, packed));
            at += 46 + name_len + extra_len + comment_len;
        }
        Ok(Self { bytes, entries })
    }

    /// One part's text, unpacked up to [`MOST_UNPACKED`]. `None` if there's no such part.
    fn text(&self, name: &str) -> Result<Option<String>, String> {
        let Some(&(data, method, packed)) = self.entries.get(name).or_else(|| self.entries.get(name.trim_start_matches('/'))) else { return Ok(None) };
        let raw = self.bytes.get(data..data.checked_add(packed).ok_or(NOT_A_WORKBOOK)?).ok_or(NOT_A_WORKBOOK)?;
        let mut out = Vec::new();
        match method {
            0 => out.extend_from_slice(raw),
            8 => {
                flate2::read::DeflateDecoder::new(raw).take(MOST_UNPACKED + 1).read_to_end(&mut out).map_err(|_| NOT_A_WORKBOOK.to_string())?;
            }
            _ => return Err("This XLSX is packed in a way Sepia doesn't read. Open it in your spreadsheet and save it again as .xlsx, or as .csv.".to_string()),
        }
        if out.len() as u64 > MOST_UNPACKED {
            return Err("This XLSX unpacks to more than 100 MB. Save the sheet as .csv, or split it into smaller files.".to_string());
        }
        Ok(Some(String::from_utf8_lossy(&out).into_owned()))
    }
}

/// One thing in an XML part: a tag opening (and whether it closes at once), a tag closing, or text.
#[derive(Debug)]
enum Xml {
    Open { name: String, attrs: Vec<(String, String)>, empty: bool },
    Close(String),
    Text(String),
}

/// A name without its namespace's prefix.
fn local(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

/// Text with XML's five named entities and character references written out. Anything else is left as it is.
fn unescape(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let Some(end) = rest.find(';').filter(|e| *e <= 10) else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        let entity = &rest[1..end];
        let written = match entity {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ if entity.starts_with("#x") || entity.starts_with("#X") => u32::from_str_radix(&entity[2..], 16).ok().and_then(char::from_u32),
            _ if entity.starts_with('#') => entity[1..].parse().ok().and_then(char::from_u32),
            _ => None,
        };
        match written {
            Some(c) => {
                out.push(c);
                rest = &rest[end + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// Reads an XML part's tags and text one after another, so a part of many small tags is never all held at once.
/// Comments, processing instructions and declarations are passed over; a document type is refused, since a workbook
/// never has one.
fn xml(text: &str) -> impl Iterator<Item = Result<Xml, String>> + '_ {
    let mut rest = text;
    std::iter::from_fn(move || {
        let next = next_xml(&mut rest).transpose();
        if matches!(next, Some(Err(_))) {
            rest = "";
        }
        next
    })
}

/// The next tag or text of `rest`, taken off it, or none at its end.
fn next_xml(at_rest: &mut &str) -> Result<Option<Xml>, String> {
    let mut rest = *at_rest;
    while !rest.is_empty() {
        let at = rest.find('<').unwrap_or(rest.len());
        if at > 0 {
            *at_rest = &rest[at..];
            return Ok(Some(Xml::Text(unescape(&rest[..at]))));
        }
        if let Some(after) = rest.strip_prefix("<!--") {
            rest = after.find("-->").map(|e| &after[e + 3..]).unwrap_or("");
            continue;
        }
        if let Some(after) = rest.strip_prefix("<![CDATA[") {
            let end = after.find("]]>").unwrap_or(after.len());
            *at_rest = after.get(end + 3..).unwrap_or("");
            return Ok(Some(Xml::Text(after[..end].to_string())));
        }
        if rest.starts_with("<!") {
            return Err(NOT_A_WORKBOOK.to_string());
        }
        if let Some(after) = rest.strip_prefix("<?") {
            rest = after.find("?>").map(|e| &after[e + 2..]).unwrap_or("");
            continue;
        }
        // The tag ends at the first `>` outside a quoted value.
        let mut quote = None;
        let end = rest
            .char_indices()
            .find(|&(_, c)| match (quote, c) {
                (None, '"' | '\'') => {
                    quote = Some(c);
                    false
                }
                (Some(q), c) if c == q => {
                    quote = None;
                    false
                }
                (None, '>') => true,
                _ => false,
            })
            .map(|(i, _)| i)
            .ok_or(NOT_A_WORKBOOK)?;
        let tag = &rest[1..end];
        *at_rest = &rest[end + 1..];
        if let Some(name) = tag.strip_prefix('/') {
            return Ok(Some(Xml::Close(local(name.trim()).to_string())));
        }
        let empty = tag.ends_with('/');
        let tag = tag.trim_end_matches('/');
        let name_end = tag.find(|c: char| c.is_whitespace()).unwrap_or(tag.len());
        let name = local(&tag[..name_end]).to_string();
        let mut attrs = Vec::new();
        let mut a = tag[name_end..].trim_start();
        while let Some(eq) = a.find('=') {
            let key = local(a[..eq].trim()).to_string();
            let after = a[eq + 1..].trim_start();
            let Some(q) = after.chars().next().filter(|c| *c == '"' || *c == '\'') else { break };
            let Some(close) = after[1..].find(q) else { break };
            attrs.push((key, unescape(&after[1..1 + close])));
            a = after[close + 2..].trim_start();
        }
        return Ok(Some(Xml::Open { name, attrs, empty }));
    }
    *at_rest = "";
    Ok(None)
}

fn attr<'a>(attrs: &'a [(String, String)], name: &str) -> Option<&'a str> {
    attrs.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
}

/// A cell reference's column, counted from 0: `C7` is 2.
fn column_of(reference: &str) -> Option<usize> {
    let letters: String = reference.chars().take_while(|c| c.is_ascii_alphabetic()).collect();
    if letters.is_empty() || letters.len() > 3 {
        return None;
    }
    Some(letters.to_ascii_uppercase().bytes().fold(0usize, |n, b| n * 26 + (b - b'A' + 1) as usize) - 1)
}

/// The workbook's sheets, by name, with each one's part.
fn sheets(zip: &Zip<'_>) -> Result<(Vec<(String, String)>, bool), String> {
    let workbook = zip.text("xl/workbook.xml")?.ok_or(NOT_A_WORKBOOK)?;
    let rels = zip.text("xl/_rels/workbook.xml.rels")?.unwrap_or_default();
    let mut targets = HashMap::new();
    for item in xml(&rels) {
        if let Xml::Open { name, attrs, .. } = item?
            && name == "Relationship"
            && let (Some(id), Some(target)) = (attr(&attrs, "Id"), attr(&attrs, "Target"))
        {
            let path = match target.strip_prefix('/') {
                Some(absolute) => absolute.to_string(),
                None => format!("xl/{}", target.trim_start_matches("./")),
            };
            targets.insert(id.to_string(), path);
        }
    }
    let mut found = Vec::new();
    let mut from_1904 = false;
    for item in xml(&workbook) {
        if let Xml::Open { name, attrs, .. } = item? {
            if name == "workbookPr" {
                from_1904 = matches!(attr(&attrs, "date1904"), Some("1" | "true"));
            }
            if name == "sheet"
                && let Some(sheet) = attr(&attrs, "name")
            {
                let part = attr(&attrs, "id").and_then(|id| targets.get(id).cloned()).unwrap_or_else(|| format!("xl/worksheets/sheet{}.xml", found.len() + 1));
                found.push((sheet.to_string(), part));
            }
        }
    }
    if found.is_empty() {
        return Err(NOT_A_WORKBOOK.to_string());
    }
    Ok((found, from_1904))
}

/// The text of every `<si>`: its `<t>`, or its runs' `<t>`s together, leaving out phonetic hints.
fn shared_strings(zip: &Zip<'_>) -> Result<Vec<String>, String> {
    let Some(text) = zip.text("xl/sharedStrings.xml")? else { return Ok(Vec::new()) };
    let mut out = Vec::new();
    let (mut current, mut in_t, mut in_hint, mut in_si) = (String::new(), false, false, false);
    for item in xml(&text) {
        match item? {
            Xml::Open { name, empty, .. } => match name.as_str() {
                "si" if !empty => {
                    in_si = true;
                    current.clear();
                }
                "si" => out.push(String::new()),
                "t" if !empty => in_t = true,
                "rPh" if !empty => in_hint = true,
                _ => {}
            },
            Xml::Close(name) => match name.as_str() {
                "si" if in_si => {
                    out.push(std::mem::take(&mut current));
                    in_si = false;
                }
                "t" => in_t = false,
                "rPh" => in_hint = false,
                _ => {}
            },
            Xml::Text(t) if in_t && !in_hint => current.push_str(&t),
            Xml::Text(_) => {}
        }
    }
    Ok(out)
}

/// An XLSX's sheet, the one named or the first.
fn xlsx(bytes: &[u8], how: &How<'_>) -> Result<Table, String> {
    let zip = Zip::open(bytes)?;
    let (all, from_1904) = sheets(&zip)?;
    let names: Vec<String> = all.iter().map(|(n, _)| n.clone()).collect();
    let (sheet, part) = match how.sheet.filter(|w| !w.is_empty()) {
        Some(w) => all.iter().find(|(n, _)| n == w).cloned().ok_or_else(|| format!("This workbook has no sheet called `{w}`. Its sheets are: {}.", names.join(", ")))?,
        None => all[0].clone(),
    };
    let strings = shared_strings(&zip)?;
    let text = zip.text(&part)?.ok_or(NOT_A_WORKBOOK)?;

    let mut grid: Vec<(usize, Vec<Cell>)> = Vec::new();
    let mut row: Vec<Cell> = Vec::new();
    let mut row_number = 0usize;
    // The cell being read: its column, its type, and its value's text so far.
    let mut cell: Option<(usize, String)> = None;
    let (mut value, mut in_value, mut in_inline_t) = (String::new(), false, false);
    // A small file can write millions of rows, or point millions of cells at one long text, so only the rows an import
    // could take are kept, the rest are counted, and the text of all of them together has a limit.
    let (mut past, mut held) = (0usize, 0u64);
    for item in xml(&text) {
        match item? {
            Xml::Open { name, attrs, empty } => match name.as_str() {
                "row" => {
                    row_number = attr(&attrs, "r").and_then(|r| r.parse().ok()).unwrap_or(row_number + 1);
                    row.clear();
                }
                "c" => {
                    let column = attr(&attrs, "r").and_then(column_of).unwrap_or(row.len());
                    let kind = attr(&attrs, "t").unwrap_or("n").to_string();
                    value.clear();
                    if empty {
                        cell = None;
                    } else {
                        cell = Some((column, kind));
                    }
                }
                "v" if !empty => in_value = true,
                "t" if !empty && cell.is_some() => in_inline_t = true,
                _ => {}
            },
            Xml::Close(name) => match name.as_str() {
                "v" => in_value = false,
                "t" => in_inline_t = false,
                "c" => {
                    if let Some((column, kind)) = cell.take() {
                        if column >= MOST_COLUMNS {
                            return Err(format!("This sheet has more than {MOST_COLUMNS} columns, the most an import takes. Leave out the columns that aren't imported."));
                        }
                        let v = std::mem::take(&mut value);
                        let read = match kind.as_str() {
                            "s" => v.trim().parse::<usize>().ok().and_then(|i| strings.get(i).cloned()).map(Cell::Text).unwrap_or(Cell::Empty),
                            "b" => Cell::Bool(v.trim() == "1"),
                            // An error such as #N/A is read as empty where it's placed, and said.
                            "e" => if v.trim().is_empty() { Cell::Empty } else { Cell::Text(v) },
                            "str" | "inlineStr" | "d" => Cell::Text(v),
                            _ => v.trim().parse::<f64>().map(Cell::Number).unwrap_or(if v.trim().is_empty() { Cell::Empty } else { Cell::Text(v) }),
                        };
                        if row.len() <= column {
                            row.resize(column + 1, Cell::Empty);
                        }
                        row[column] = read;
                    }
                }
                "row" => {
                    let cells = std::mem::take(&mut row);
                    if cells.iter().all(Cell::is_empty) {
                        continue;
                    }
                    if grid.len() >= MOST_ROWS + HEADER_WITHIN {
                        past += 1;
                        continue;
                    }
                    held += cells.iter().map(|c| if let Cell::Text(t) = c { t.len() as u64 } else { 0 }).sum::<u64>();
                    if held > MOST_UNPACKED {
                        return Err("This sheet holds more than 100 MB of text. Leave out the columns that aren't imported, or split it into smaller files.".to_string());
                    }
                    grid.push((row_number, cells));
                }
                _ => {}
            },
            Xml::Text(t) if in_value || in_inline_t => value.push_str(&t),
            Xml::Text(_) => {}
        }
    }
    let read = table("xlsx", grid, how)?;
    let total = read.total + past;
    Ok(Table { sheets: names, sheet: Some(sheet), from_1904, total, more: total > MOST_ROWS, ..read })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::io::Write;

    /// A zip of the parts given, deflated, as a spreadsheet saves an XLSX.
    pub(crate) fn zip(parts: &[(&str, &str)]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut central = Vec::new();
        for (name, text) in parts {
            let mut packed = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
            packed.write_all(text.as_bytes()).unwrap();
            let packed = packed.finish().unwrap();
            let offset = out.len() as u32;
            let header = |sig: &[u8], central: bool| {
                let mut h = Vec::new();
                h.extend_from_slice(sig);
                if central {
                    h.extend_from_slice(&20u16.to_le_bytes());
                }
                h.extend_from_slice(&20u16.to_le_bytes());
                h.extend_from_slice(&0u16.to_le_bytes());
                h.extend_from_slice(&8u16.to_le_bytes());
                h.extend_from_slice(&[0; 4]);
                h.extend_from_slice(&[0; 4]);
                h.extend_from_slice(&(packed.len() as u32).to_le_bytes());
                h.extend_from_slice(&(text.len() as u32).to_le_bytes());
                h.extend_from_slice(&(name.len() as u16).to_le_bytes());
                h.extend_from_slice(&0u16.to_le_bytes());
                if central {
                    // Its comment's length, disk, and inner and outer attributes, then where its local header is.
                    h.extend_from_slice(&[0; 10]);
                    h.extend_from_slice(&offset.to_le_bytes());
                }
                h.extend_from_slice(name.as_bytes());
                h
            };
            out.extend(header(&[0x50, 0x4B, 0x03, 0x04], false));
            out.extend_from_slice(&packed);
            central.extend(header(&[0x50, 0x4B, 0x01, 0x02], true));
        }
        let at = out.len() as u32;
        out.extend_from_slice(&central);
        out.extend_from_slice(&[0x50, 0x4B, 0x05, 0x06, 0, 0, 0, 0]);
        out.extend_from_slice(&(parts.len() as u16).to_le_bytes());
        out.extend_from_slice(&(parts.len() as u16).to_le_bytes());
        out.extend_from_slice(&(central.len() as u32).to_le_bytes());
        out.extend_from_slice(&at.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }

    /// An XLSX with one sheet per `(name, rows)`, each row's cells written as Excel writes them: text shared, numbers
    /// as numbers, `true`/`false` as yes-or-no.
    pub(crate) fn workbook(sheets: &[(&str, Vec<Vec<&str>>)]) -> Vec<u8> {
        let mut strings: Vec<String> = Vec::new();
        let mut parts: Vec<(String, String)> = Vec::new();
        let mut listed = String::new();
        let mut rels = String::new();
        for (i, (name, rows)) in sheets.iter().enumerate() {
            listed.push_str(&format!(r#"<sheet name="{name}" sheetId="{n}" r:id="rId{n}"/>"#, n = i + 1));
            rels.push_str(&format!(r#"<Relationship Id="rId{n}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet{n}.xml"/>"#, n = i + 1));
            let mut data = String::new();
            for (r, row) in rows.iter().enumerate() {
                data.push_str(&format!(r#"<row r="{}">"#, r + 1));
                for (c, value) in row.iter().enumerate() {
                    if value.is_empty() {
                        continue;
                    }
                    let at = format!("{}{}", (b'A' + c as u8) as char, r + 1);
                    if value.parse::<f64>().is_ok() {
                        data.push_str(&format!(r#"<c r="{at}"><v>{value}</v></c>"#));
                    } else if *value == "true" || *value == "false" {
                        data.push_str(&format!(r#"<c r="{at}" t="b"><v>{}</v></c>"#, if *value == "true" { 1 } else { 0 }));
                    } else {
                        let escaped = value.replace('&', "&amp;").replace('<', "&lt;");
                        let index = strings.iter().position(|s| *s == escaped).unwrap_or_else(|| {
                            strings.push(escaped.clone());
                            strings.len() - 1
                        });
                        data.push_str(&format!(r#"<c r="{at}" t="s"><v>{index}</v></c>"#));
                    }
                }
                data.push_str("</row>");
            }
            parts.push((
                format!("xl/worksheets/sheet{}.xml", i + 1),
                format!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>{data}</sheetData></worksheet>"#),
            ));
        }
        let shared: String = strings.iter().map(|s| format!("<si><t>{s}</t></si>")).collect();
        let mut all = vec![
            ("xl/workbook.xml".to_string(), format!(r#"<?xml version="1.0"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets>{listed}</sheets></workbook>"#)),
            ("xl/_rels/workbook.xml.rels".to_string(), format!(r#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{rels}</Relationships>"#)),
            ("xl/sharedStrings.xml".to_string(), format!(r#"<?xml version="1.0"?><sst xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">{shared}</sst>"#)),
        ];
        all.extend(parts);
        let borrowed: Vec<(&str, &str)> = all.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
        zip(&borrowed)
    }

    fn texts(t: &Table) -> Vec<Vec<String>> {
        t.rows.iter().map(|(_, r)| r.iter().map(Cell::text).collect()).collect()
    }

    #[test]
    fn a_csv_with_semicolons_quotes_and_line_breaks_reads_as_its_rows() {
        let t = read("kunden.csv", "\u{feff}Name;Ort;Notiz\r\nMüller GmbH;Köln;\"Sagt \"\"hallo\"\"; zweimal\"\r\n\r\n\"Zwei\nZeilen\";Bonn;\r\n".as_bytes(), &How::default()).unwrap();
        assert_eq!(t.delimiter, Some(';'));
        assert_eq!(t.headers, vec!["Name", "Ort", "Notiz"]);
        assert_eq!(texts(&t), vec![vec!["Müller GmbH", "Köln", "Sagt \"hallo\"; zweimal"], vec!["Zwei\nZeilen", "Bonn", ""]]);
        assert_eq!(t.rows[0].0, 2);
        assert_eq!(t.rows[1].0, 4, "the row's number is the line it starts on");
    }

    #[test]
    fn a_csv_from_old_excel_reads_in_windows_1252_and_utf_16_too() {
        let t = read("a.csv", b"Name,Price\nCaf\xe9 \x80,12\n", &How::default()).unwrap();
        assert_eq!(texts(&t), vec![vec!["Café €", "12"]]);
        let mut wide = vec![0xFF, 0xFE];
        for unit in "Name\tCity\nÅsa\tOslo\n".encode_utf16() {
            wide.extend_from_slice(&unit.to_le_bytes());
        }
        let t = read("a.txt", &wide, &How::default()).unwrap();
        assert_eq!(t.delimiter, Some('\t'));
        assert_eq!(texts(&t), vec![vec!["Åsa", "Oslo"]]);
    }

    #[test]
    fn a_character_the_store_cant_hold_is_left_out_and_its_row_said() {
        let t = read("a.csv", "Name,City\nAnn\0 Lee,Oslo\nBo Kim,Ro\u{200b}me\nCy\u{a0}Dorn,Bonn\n".as_bytes(), &How::default()).unwrap();
        assert_eq!(texts(&t), vec![vec!["Ann Lee", "Oslo"], vec!["Bo Kim", "Rome"], vec!["Cy Dorn", "Bonn"]]);
        assert_eq!(t.hidden, vec![2, 3], "a no-break space is only a space");
        assert!(read("a.csv", &[7u8, 0, 1, 2, 3, 0, 0, 9, 65, 66], &How::default()).unwrap_err().contains("isn't a CSV"));
    }

    #[test]
    fn blank_and_repeated_headers_get_names_of_their_own() {
        let t = csv("Name,,Name\na,b,c\n", &How::default()).unwrap();
        assert_eq!(t.headers, vec!["Name", "Column 2", "Name (2)"]);
    }

    fn plain(text: &str) -> Table {
        csv(text, &How::default()).unwrap()
    }

    #[test]
    fn a_stray_quote_is_part_of_the_text_and_one_that_hides_a_column_is_refused() {
        let t = plain("Name,Size,City\nPipe,\"5 in,Bonn\nHose,3,Ulm\n\"Tap, brass\",2,Köln\n");
        assert_eq!(texts(&t), vec![vec!["Pipe", "\"5 in", "Bonn"], vec!["Hose", "3", "Ulm"], vec!["Tap, brass", "2", "Köln"]]);
        assert_eq!(t.quotes, vec![2]);
        let t = plain("Name,City\nAnn,Oslo\n\"Bo,Rome\n");
        assert_eq!((texts(&t), t.quotes), (vec![vec!["Ann".into(), "Oslo".into()], vec!["\"Bo".into(), "Rome".into()]], vec![3]));
        // Quotes inside a cell are its text, and nothing to say.
        let t = plain("Name,City\n\"Big\" Bob,Oslo\n5\" pipe,Rome\n");
        assert_eq!(texts(&t), vec![vec!["\"Big\" Bob", "Oslo"], vec!["5\" pipe", "Rome"]]);
        assert!(t.quotes.is_empty());
        let torn = csv("Name,Note,City\nAnn,\"one\ntwo,Oslo\nBo,x,Rome\nCy,y,Bonn\n", &How::default()).unwrap_err();
        assert!(torn.contains("row 2 is never closed"), "{torn}");
    }

    #[test]
    fn an_empty_file_an_old_xls_and_another_kind_of_file_are_refused_with_what_to_do() {
        assert!(read("a.xls", &[0xD0, 0xCF, 0x11, 0xE0, 0, 0], &How::default()).unwrap_err().contains(".xlsx"));
        assert!(read("a.csv", b"", &How::default()).unwrap_err().contains("is empty"));
        assert!(read("a.csv", b" \r\n\r\n", &How::default()).unwrap_err().contains("is empty"));
        assert!(read("a.csv", b",,\n,,\n", &How::default()).unwrap_err().contains("holds nothing"));
    }

    #[test]
    fn more_rows_than_an_import_takes_are_cut_and_said() {
        let mut text = "n\n".to_string();
        for i in 0..MOST_ROWS + 10 {
            text.push_str(&format!("name {i}\n"));
        }
        let t = plain(&text);
        assert_eq!((t.rows.len(), t.total, t.more), (MOST_ROWS, MOST_ROWS + 10, true));
    }

    #[test]
    fn the_columns_are_split_by_what_splits_them_evenly_or_by_what_the_file_says() {
        for (text, split) in [
            ("Name|City\nAnn, Bo|Oslo\nCy|Rome\n", '|'),
            ("Report, November\n\nName;City;Total\nAnn;Oslo;1,50\nBo;Rome;2,50\nCy;Bonn;3,50\n", ';'),
            ("Name;Price\nAnn;1,50\nBo;2,50\n", ';'),
            ("sep=;\nName;City\nAnn;Oslo\n", ';'),
            ("\"sep=|\"\r\nName|City\r\nAnn|Oslo\r\n", '|'),
            ("Name\nAnn\nBo\n", ','),
        ] {
            let t = plain(text);
            assert_eq!(t.delimiter, Some(split), "{text}");
            assert_eq!(t.headers[0], "Name", "{text}");
        }
        let t = plain("sep=;\nName;City\nAnn;Oslo\n");
        assert_eq!((t.header_row, t.rows[0].0, t.header_found), (2, 3, false), "rows are counted as the file has them");
    }

    #[test]
    fn the_headers_are_found_under_a_title_and_a_file_without_any_says_so() {
        for (text, row) in [
            ("Name,Email,City\nAnn,a@x.example,Oslo\nBo,b@x.example,Rome\n", 1),
            ("Lead list November,,\nExported 2026-11-01,,\n\nName,Email,City\nAnn,a@x.example,Oslo\nBo,b@x.example,Rome\nCy,,Bonn\nDi,d@x.example,Ulm\n", 4),
            ("Ann,a@x.example,Oslo\nBo,b@x.example,Rome\n", 0),
            ("Ann,Oslo\nBo,Rome\nCy,Oslo\n", 0),
            ("Name,2024,2025\nAnn,10,12\nBo,11,13\n", 1),
            ("Our people\n\nName,City\nAnn,Oslo\nBo,Rome\n", 3),
            ("Name,City\n", 1),
        ] {
            let t = plain(text);
            assert_eq!(t.header_row, row, "{text}\n{:?}", t.headers);
            assert_eq!(t.header_found, row != 1, "{text}");
        }
        let t = plain("Ann,a@x.example\nBo,b@x.example\n");
        assert_eq!((t.headers.clone(), t.rows.len()), (vec!["Column 1".to_string(), "Column 2".to_string()], 2));
        // The person says otherwise.
        let say = |row| csv("Ann,Oslo\nName,City\nBo,Rome\n", &How { header_row: Some(row), ..How::default() });
        assert_eq!(say(2).unwrap().headers, vec!["Name", "City"]);
        assert_eq!(say(0).unwrap().rows.len(), 3);
        assert!(say(9).unwrap_err().contains("Row 9"));
    }

    #[test]
    fn an_xlsx_reads_its_first_sheet_or_the_one_named_with_numbers_text_and_yes_or_no() {
        let bytes = workbook(&[
            ("Clients", vec![vec!["Name", "Postcode", "Active"], vec!["Acme & Co", "01067", "true"], vec!["Bolt", "80331", "false"]]),
            ("Other", vec![vec!["X"], vec!["1"]]),
        ]);
        let t = read("clients.xlsx", &bytes, &How::default()).unwrap();
        assert_eq!(t.kind, "xlsx");
        assert_eq!(t.sheets, vec!["Clients", "Other"]);
        assert_eq!(t.headers, vec!["Name", "Postcode", "Active"]);
        assert_eq!(t.rows[0].1, vec![Cell::Text("Acme & Co".into()), Cell::Number(1067.0), Cell::Bool(true)]);
        assert_eq!(t.rows[1].1[2], Cell::Bool(false));
        let other = read("clients.xlsx", &bytes, &How { sheet: Some("Other"), ..How::default() }).unwrap();
        assert_eq!(other.rows[0].1, vec![Cell::Number(1.0)]);
        assert!(read("clients.xlsx", &bytes, &How { sheet: Some("Nope"), ..How::default() }).unwrap_err().contains("Clients, Other"));
    }

    #[test]
    fn an_xlsx_cell_skipped_by_excel_keeps_its_column() {
        let sheet = r#"<worksheet><sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>A</t></is></c><c r="C1" t="inlineStr"><is><r><t>C</t></r><r><t>!</t></r></is></c></row><row r="3"><c r="C3"><v>2.5</v></c></row></sheetData></worksheet>"#;
        let bytes = zip(&[
            ("xl/workbook.xml", r#"<workbook><workbookPr date1904="1"/><sheets><sheet name="S" sheetId="1" r:id="rId1"/></sheets></workbook>"#),
            ("xl/_rels/workbook.xml.rels", r#"<Relationships><Relationship Id="rId1" Target="/xl/worksheets/s.xml"/></Relationships>"#),
            ("xl/worksheets/s.xml", sheet),
        ]);
        let t = read("x.xlsx", &bytes, &How::default()).unwrap();
        assert!(t.from_1904);
        assert_eq!(t.headers, vec!["A", "Column 2", "C!"]);
        assert_eq!(t.rows, vec![(3, vec![Cell::Empty, Cell::Empty, Cell::Number(2.5)])]);
    }

    #[test]
    fn a_workbook_with_a_document_type_or_cut_short_is_refused() {
        let bytes = zip(&[("xl/workbook.xml", r#"<!DOCTYPE x [<!ENTITY a "aaaa">]><workbook/>"#)]);
        assert!(read("x.xlsx", &bytes, &How::default()).is_err());
        let whole = workbook(&[("S", vec![vec!["a"], vec!["b"]])]);
        assert!(read("x.xlsx", &whole[..whole.len() / 2], &How::default()).is_err());
    }

    /// A workbook with this for its only sheet's rows, and one shared text.
    fn written(rows: &str, shared: &str) -> Vec<u8> {
        zip(&[
            ("xl/workbook.xml", r#"<workbook xmlns:r="r"><sheets><sheet name="S" sheetId="1" r:id="rId1"/></sheets></workbook>"#),
            ("xl/_rels/workbook.xml.rels", r#"<Relationships><Relationship Id="rId1" Target="worksheets/sheet1.xml"/></Relationships>"#),
            ("xl/sharedStrings.xml", &format!("<sst><si><t>{shared}</t></si></sst>")),
            ("xl/worksheets/sheet1.xml", &format!("<worksheet><sheetData>{rows}</sheetData></worksheet>")),
        ])
    }

    #[test]
    fn a_small_xlsx_that_unpacks_into_a_huge_one_is_counted_or_refused_and_never_kept_whole() {
        // Rows with nothing in them aren't kept or counted.
        let head = r#"<row><c r="A1" t="inlineStr"><is><t>number</t></is></c></row>"#;
        let empty = written(&format!("{head}{}<row><c><v>7</v></c></row>", "<row/>".repeat(300_000)), "x");
        let table = read("x.xlsx", &empty, &How::default()).unwrap();
        assert_eq!((table.total, table.rows.len()), (1, 1));
        // More rows than an import takes are counted, and only as many as it takes are kept.
        let many = written(&format!("{head}{}", "<row><c><v>7</v></c></row>".repeat(MOST_ROWS + 500)), "x");
        let table = read("x.xlsx", &many, &How::default()).unwrap();
        assert_eq!((table.total, table.rows.len(), table.more), (MOST_ROWS + 500, MOST_ROWS, true));
        // One long text that every cell points at is refused once it comes to more than 100 MB.
        let long = written(&format!("{head}{}", r#"<row><c t="s"><v>0</v></c></row>"#.repeat(200)), &"a".repeat(1_000_000));
        let refused = read("x.xlsx", &long, &How::default()).err().unwrap();
        assert!(refused.contains("100 MB"), "{refused}");
    }
}
