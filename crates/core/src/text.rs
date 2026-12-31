//! Text as firms' files hold it. An older encoding is picked by how much its words look like words, and the person
//! chooses when none stands out. Characters Postgres can't hold, that can't be seen or that turn the reading direction
//! are taken out, and accents are NFC. Header names become ASCII.

use encoding_rs::Encoding;
use std::collections::BTreeSet;
use unicode_normalization::UnicodeNormalization;

// --- Characters -----------------------------------------------------------------------------------------------------

/// Whether a joiner may sit beside this character: letters of the scripts that join them, and emoji.
fn joins(c: char) -> bool {
    matches!(c as u32, 0x0590..=0x109F | 0x1780..=0x18AF | 0x1900..=0x1CFF | 0x2190..=0x2BFF | 0xA840..=0xABFF | 0xFB1D..=0xFDFF | 0xFE0F | 0xFE70..=0xFEFC | 0x1F000..=0x1FAFF)
}

/// Whether a character is one [`clean`] takes out or writes as a plain space.
fn unclean(c: char) -> bool {
    match c as u32 {
        0x09 | 0x0A => false,
        0..=0x1F | 0x7F..=0xA0 | 0xAD | 0x061C | 0x180E | 0x2000..=0x200F | 0x2028..=0x202F | 0x205F..=0x206F | 0x3000 | 0xFEFF | 0xFFF9..=0xFFFB | 0xE0000..=0xE007F => true,
        n => n & 0xFFFE == 0xFFFE,
    }
}

/// Text as [`cleaned`] keeps it.
pub fn clean(text: &str) -> String {
    cleaned(text).0
}

/// Text as it's kept: accents joined to their letters, every kind of space a space, and nothing that can't be held, can't
/// be seen or turns the reading direction around. Line breaks and tabs stay. Also says whether
/// anything was left out, for the person to be told.
pub fn cleaned(text: &str) -> (String, bool) {
    if text.is_ascii() && !text.chars().any(unclean) {
        return (text.to_string(), false);
    }
    let mut left_out = false;
    let chars: Vec<char> = text.nfc().collect();
    let mut out = String::with_capacity(text.len());
    for (i, &c) in chars.iter().enumerate() {
        if !unclean(c) {
            out.push(c);
            continue;
        }
        match c as u32 {
            0xA0 | 0x2000..=0x200A | 0x202F | 0x205F | 0x3000 => out.push(' '),
            0x2028 | 0x2029 | 0x85 => out.push('\n'),
            // A joiner between two letters that need it, or in an emoji.
            0x200C | 0x200D if out.chars().next_back().is_some_and(joins) && chars.get(i + 1).copied().is_some_and(joins) => out.push(c),
            // The tags that make a flag of a region follow a black flag.
            0xE0020..=0xE007F if out.chars().next_back().is_some_and(|p| p == '\u{1F3F4}' || (0xE0020..=0xE007E).contains(&(p as u32))) => out.push(c),
            0x0D => {}
            _ => left_out = true,
        }
    }
    (out, left_out)
}

/// Text as it's compared: clean, without case, and with its spaces as one.
pub fn compared(text: &str) -> String {
    clean(text).split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

/// The digits of other scripts, and full-width ones with the marks written beside them, as plain digits: `٣` and `３`
/// are 3. Anything else stays.
pub fn plain_digits(text: &str) -> String {
    if text.is_ascii() {
        return text.to_string();
    }
    const ZEROS: [u32; 9] = [0x0660, 0x06F0, 0x0966, 0x09E6, 0x0A66, 0x0AE6, 0x0BE6, 0x0E50, 0xFF10];
    text.chars()
        .map(|c| match c {
            '٫' => '.',
            '٬' => ',',
            '−' | '－' | '‑' | '–' => '-',
            '．' | '。' => '.',
            '，' => ',',
            '／' => '/',
            '：' => ':',
            '＋' => '+',
            '（' => '(',
            '）' => ')',
            c => {
                let n = c as u32;
                ZEROS.iter().find(|z| (**z..**z + 10).contains(&n)).and_then(|z| char::from_digit(n - z, 10)).unwrap_or(c)
            }
        })
        .collect()
}

// --- Other scripts in Latin letters ---------------------------------------------------------------------------------

/// A letter in Latin letters, as names are usually written, or nothing when its script isn't spelled that way. The four
/// German letters are as German writes them without: `ü` is `ue`.
fn latin(c: char) -> Option<&'static str> {
    Some(match c {
        'ä' => "ae",
        'ö' => "oe",
        'ü' => "ue",
        'ß' => "ss",
        'æ' => "ae",
        'œ' => "oe",
        'ø' => "o",
        'å' => "a",
        'ł' => "l",
        'đ' | 'ð' => "d",
        'þ' => "th",
        'ı' => "i",
        'ħ' => "h",
        'ŧ' => "t",
        // Cyrillic: Russian, then what Ukrainian, Belarusian, Serbian, Macedonian and Bulgarian add.
        'а' => "a",
        'б' => "b",
        'в' => "v",
        'г' | 'ґ' => "g",
        'д' => "d",
        'е' | 'ё' | 'э' => "e",
        'ж' => "zh",
        'з' => "z",
        'и' | 'і' => "i",
        'й' | 'ј' => "y",
        'к' => "k",
        'л' => "l",
        'м' => "m",
        'н' => "n",
        'о' => "o",
        'п' => "p",
        'р' => "r",
        'с' => "s",
        'т' => "t",
        'у' | 'ў' => "u",
        'ф' => "f",
        'х' => "kh",
        'ц' => "ts",
        'ч' | 'ћ' => "ch",
        'ш' => "sh",
        'щ' => "shch",
        'ъ' | 'ь' => "",
        'ы' => "y",
        'ю' => "yu",
        'я' => "ya",
        'є' => "ye",
        'ї' => "yi",
        'ђ' => "dj",
        'љ' => "lj",
        'њ' => "nj",
        'џ' => "dz",
        'ѓ' => "g",
        'ќ' => "k",
        'ѕ' => "dz",
        // Greek.
        'α' => "a",
        'β' => "v",
        'γ' => "g",
        'δ' => "d",
        'ε' => "e",
        'ζ' => "z",
        'η' | 'ι' => "i",
        'θ' => "th",
        'κ' => "k",
        'λ' => "l",
        'μ' => "m",
        'ν' => "n",
        'ξ' => "x",
        'ο' | 'ω' => "o",
        'π' => "p",
        'ρ' => "r",
        'σ' | 'ς' => "s",
        'τ' => "t",
        'υ' => "y",
        'φ' => "f",
        'χ' => "ch",
        'ψ' => "ps",
        _ => return None,
    })
}

/// A letter without its accents: `é` is `e`, and `ё` is `е`.
fn unaccented(c: char) -> impl Iterator<Item = char> {
    c.nfd().filter(|d| !unicode_normalization::char::is_combining_mark(*d))
}

/// One character in lower-case Latin letters: nothing when it's a letter whose script isn't spelled that way, and itself
/// when it's already ASCII.
fn written(c: char) -> Option<String> {
    if c.is_ascii() {
        return Some(c.to_ascii_lowercase().to_string());
    }
    let mut out = String::new();
    for l in c.to_lowercase() {
        if let Some(s) = latin(l) {
            out.push_str(s);
            continue;
        }
        for base in unaccented(l) {
            if base.is_ascii() {
                out.push(base);
            } else {
                out.push_str(latin(base)?);
            }
        }
    }
    Some(out)
}

/// Text in lower-case Latin letters. What isn't a letter or a digit stays as it is, and so does a letter that can't be
/// written this way.
pub fn romanised(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.nfc() {
        match written(c) {
            Some(s) if c.is_alphabetic() || c.is_ascii() => out.push_str(&s),
            _ => out.push(c),
        }
    }
    out
}

/// Whether text holds letters that can't be written in Latin ones, such as Chinese or Arabic, so a name made from the
/// rest of it would leave part of it out.
pub fn cant_be_latin(text: &str) -> bool {
    text.nfc().any(|c| c.is_alphabetic() && written(c).is_none())
}

/// Lowercase hexadecimal encoding for hashes, tokens, and HMAC digests.
pub fn hex_encode(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(DIGITS[(b >> 4) as usize] as char);
        out.push(DIGITS[(b & 15) as usize] as char);
    }
    out
}

/// Decodes a hexadecimal string into raw bytes, returning `None` on odd length or non-hex bytes.
pub fn hex_decode(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) {
        return None;
    }
    let mut out = Vec::with_capacity(text.len() / 2);
    for chunk in text.as_bytes().chunks_exact(2) {
        let hi = (chunk[0] as char).to_digit(16)?;
        let lo = (chunk[1] as char).to_digit(16)?;
        out.push(((hi << 4) | lo) as u8);
    }
    Some(out)
}

// --- Encodings ------------------------------------------------------------------------------------------------------

/// A reading of a file in one encoding, for the person to choose between.
#[derive(Clone, Debug)]
pub struct Reading {
    /// The encoding's name, as `encoding` takes it back.
    pub encoding: &'static str,
    /// What people call it: the alphabet it's for.
    pub called: &'static str,
    /// Some of the file's own words, read this way.
    pub sample: String,
}

/// A file's bytes as text, and how sure Sepia is of it.
#[derive(Debug)]
pub struct Decoded {
    pub text: String,
    pub encoding: &'static str,
    pub called: &'static str,
    /// Whether the file says so itself, or one reading stands out.
    pub sure: bool,
    /// The likeliest readings, best first, when it isn't sure.
    pub others: Vec<Reading>,
}

/// An older encoding: its name, what it's for, and how its text is judged.
struct Older {
    encoding: &'static Encoding,
    called: &'static str,
    by: By,
}

/// How a reading is judged.
enum By {
    /// By the accents one language has together.
    Accents,
    /// By the letters its language uses most.
    Letters(&'static str),
    /// By how many of its characters are everyday ones, whose first byte is in this range and second at least this.
    Everyday(std::ops::RangeInclusive<u8>, u8),
}

/// The older encodings a spreadsheet may be saved in, the likeliest first.
static OLDER: [Older; 16] = [
    Older { encoding: encoding_rs::WINDOWS_1252, called: "Western European", by: By::Accents },
    Older { encoding: encoding_rs::WINDOWS_1250, called: "Central European", by: By::Accents },
    Older { encoding: encoding_rs::WINDOWS_1254, called: "Turkish", by: By::Accents },
    Older { encoding: encoding_rs::WINDOWS_1257, called: "Baltic", by: By::Accents },
    Older { encoding: encoding_rs::WINDOWS_1251, called: "Cyrillic", by: By::Letters("оеаинтсрвлкмдпуяі") },
    Older { encoding: encoding_rs::KOI8_R, called: "Cyrillic (KOI8)", by: By::Letters("оеаинтсрвлкмдпуяі") },
    Older { encoding: encoding_rs::IBM866, called: "Cyrillic (DOS)", by: By::Letters("оеаинтсрвлкмдпуяі") },
    Older { encoding: encoding_rs::WINDOWS_1253, called: "Greek", by: By::Letters("αοιετσνηυρπκμλωάίόέή") },
    Older { encoding: encoding_rs::WINDOWS_1255, called: "Hebrew", by: By::Letters("יוהלארתבשמנם") },
    Older { encoding: encoding_rs::WINDOWS_1256, called: "Arabic", by: By::Letters("اليمونرتبةعدسفهكحق") },
    Older { encoding: encoding_rs::WINDOWS_874, called: "Thai", by: By::Letters("ารนอกเงมยลวดทสตะปบคหแจพชขใไโผ่้ี็ัิืุู์") },
    Older { encoding: encoding_rs::GB18030, called: "Chinese", by: By::Everyday(0xB0..=0xD7, 0xA1) },
    Older { encoding: encoding_rs::BIG5, called: "Chinese (traditional)", by: By::Everyday(0xA4..=0xC6, 0x40) },
    Older { encoding: encoding_rs::SHIFT_JIS, called: "Japanese", by: By::Everyday(0x88..=0x97, 0x40) },
    Older { encoding: encoding_rs::EUC_JP, called: "Japanese (EUC)", by: By::Everyday(0xB0..=0xCF, 0xA1) },
    Older { encoding: encoding_rs::EUC_KR, called: "Korean", by: By::Everyday(0xB0..=0xC8, 0xA1) },
];

/// The accented letters each language written in Latin letters uses. A file's accents are nearly all one of these.
const ACCENTS: [&str; 14] = [
    "äöüßéèà",
    "àâæçéèêëîïôœùûüÿ",
    "áéíñóúü",
    "ãáàâçéêíõóôúü",
    "àèéìíòóùú",
    "åäöæøéü",
    "éëïóöüèê",
    "ąćęłńóśźż",
    "áčďéěíňóřšťúůýžľĺŕôä",
    "áéíóöőúüű",
    "ăâîșțşţ",
    "čćđšž",
    "çğıöşüâîû",
    "āčēģīķļņšūžąęėįųõäöü",
];

/// How much of a file is looked at to tell its encoding.
const LOOKED_AT: usize = 256 * 1024;

/// Whether a word has its capitals where words have them: none, only the first, or all.
fn well_cased(word: &[char]) -> bool {
    let cased = |c: &&char| c.is_uppercase() || c.is_lowercase();
    let mut letters = word.iter().filter(cased);
    let Some(first) = letters.next() else { return true };
    let (upper, all) = letters.fold((0, 0), |(u, n), c| (u + usize::from(c.is_uppercase()), n + 1));
    upper == 0 || (first.is_uppercase() && upper == all)
}

fn is_latin(c: char) -> bool {
    c.is_ascii_alphabetic() || matches!(c as u32, 0xAA | 0xBA | 0xC0..=0x24F)
}

/// Whether a word's Thai vowels and tones each stand on a consonant, as they must.
fn well_marked(word: &[char]) -> bool {
    let mark = |c: char| matches!(c as u32, 0x0E31 | 0x0E33..=0x0E3A | 0x0E47..=0x0E4E);
    word.iter().enumerate().all(|(i, c)| !mark(*c) || i.checked_sub(1).is_some_and(|p| mark(word[p]) || (0x0E01..=0x0E2E).contains(&(word[p] as u32))))
}

/// How much a reading of a file looks like words, from 0 to 1.
fn looks_like_words(text: &str, bytes: &[u8], older: &Older) -> f64 {
    if let By::Everyday(leads, trail) = &older.by {
        return everyday(text, bytes, leads, *trail);
    }
    let (mut words, mut good) = (0usize, 0usize);
    let mut accents: Vec<char> = Vec::new();
    let mut others: Vec<char> = Vec::new();
    // A word here runs on through symbols an old encoding could have misread as part of it.
    for word in text.split(|c: char| c.is_ascii() && !c.is_ascii_alphabetic()) {
        // Quotes, dashes and spaces around a word aren't part of it.
        let word = word.trim_matches(|c: char| matches!(c, '\u{A0}' | '“' | '”' | '„' | '‘' | '’' | '«' | '»' | '–' | '—' | '…' | '€' | '°' | '·' | '•' | '№'));
        if word.is_ascii() {
            continue;
        }
        words += 1;
        let chars: Vec<char> = word.chars().collect();
        let fine = |c: &char| c.is_alphabetic() || unicode_normalization::char::is_combining_mark(*c) || *c == '’' || (*c as u32) & 0xFF80 == 0x0E00;
        let latin = chars.iter().filter(|c| is_latin(**c)).count();
        // Accents stand among plain letters, never three in a row.
        let run = chars.split(char::is_ascii).map(<[char]>::len).max().unwrap_or(0);
        let one_script = if matches!(older.by, By::Accents) { latin == chars.len() && run <= 2 } else { latin == 0 };
        if chars.iter().all(fine) && one_script && well_cased(&chars) && well_marked(&chars) {
            good += 1;
        }
        for c in chars.iter().filter(|c| !c.is_ascii()).flat_map(|c| c.to_lowercase()) {
            if is_latin(c) { accents.push(c) } else { others.push(c) }
        }
    }
    if words == 0 {
        return 0.9;
    }
    let shape = good as f64 / words as f64;
    let share = |letters: &[char], of: &str| if letters.is_empty() { 0.0 } else { letters.iter().filter(|c| of.contains(**c)).count() as f64 / letters.len() as f64 };
    let language = match older.by {
        By::Accents => ACCENTS.iter().map(|a| share(&accents, a)).fold(0.0, f64::max),
        By::Letters(most) => (share(&others, most) / 0.75).min(1.0),
        By::Everyday(..) => 1.0,
    };
    shape * language
}

/// How much of a file in a two-byte encoding is everyday characters, from 0 to 1: the ones its standard lists first,
/// which are those used most, and the kana or Hangul only that language writes.
fn everyday(text: &str, bytes: &[u8], leads: &std::ops::RangeInclusive<u8>, trail: u8) -> f64 {
    let (mut pairs, mut usual, mut at) = (0usize, 0usize, 0usize);
    while at < bytes.len() {
        if bytes[at] < 0x80 {
            at += 1;
            continue;
        }
        let second = bytes.get(at + 1).copied().unwrap_or(0);
        pairs += 1;
        if leads.contains(&bytes[at]) && second >= trail {
            usual += 1;
        }
        at += 2;
    }
    if pairs == 0 {
        return 0.0;
    }
    let kana = text.chars().filter(|c| matches!(*c as u32, 0x3041..=0x30FF)).count();
    let marks = text.chars().filter(|c| matches!(*c as u32, 0x3000..=0x3020 | 0xFF01..=0xFF5E)).count();
    let known = text.chars().filter(|c| EVERYDAY.contains(*c)).count();
    let share = ((usual + kana + marks) as f64 / pairs as f64).min(1.0);
    // Characters every such file has say it's really this one, since several encodings share the same bytes.
    0.75 * share + 0.25 * ((known + kana) as f64 / pairs as f64 / 0.12).min(1.0)
}

/// The characters Chinese, Japanese and Korean text uses most, and those that head a list of people or things.
const EVERYDAY: &str = "的一是不了在人有我他这中大来上国个到说们为子和你地出道也时年得就那要下以生会自着去之过家学对可她里后小么心多天而能好都然没日于起还发成事只作当想看文无开手十用主行方又如前所本见经头面公同三已老从动两长司名姓电话址编号日期金额状态地址部门数量单价型類這來國個說們為時會對後麼發當無開經頭從動兩長話號額狀態門單價北京海東西南市氏電会社株式名前住所担番号業務売上金額部課月店가이다는을의에하고기지사한로도리자어시그대정인전주회화이름번호부상일명성서울";

/// A sample of a file's own words that aren't plain letters, for the person to tell a reading by.
fn sample(text: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    let mut length = 0;
    for cell in text.split(['\n', '\r', ',', ';', '\t', '|', '"']).map(str::trim).filter(|c| !c.is_ascii()) {
        if out.contains(&cell) {
            continue;
        }
        length += cell.chars().count();
        if length > 48 && !out.is_empty() {
            break;
        }
        out.push(cell);
        if out.len() == 4 {
            break;
        }
    }
    clean(&out.join(", ").chars().take(80).collect::<String>())
}

/// What an encoding is called by, if it's one a file can be read in.
fn older(name: &str) -> Option<&'static Older> {
    OLDER.iter().find(|o| o.encoding.name().eq_ignore_ascii_case(name))
}

/// Which bytes of UTF-16 without its mark are the empty half of plain letters: 1 for little-endian, 0 for big.
fn unmarked_utf_16(bytes: &[u8]) -> Option<usize> {
    let head = &bytes[..bytes.len().min(4096) & !1];
    if head.len() < 4 {
        return None;
    }
    let empty = |half: usize| head.iter().skip(half).step_by(2).filter(|b| **b == 0).count() * 2;
    let (even, odd) = (empty(0), empty(1));
    if odd * 10 > head.len() * 4 && even * 20 < head.len() {
        Some(1)
    } else if even * 10 > head.len() * 4 && odd * 20 < head.len() {
        Some(0)
    } else {
        None
    }
}

/// Whether bytes are UTF-16, marked or not, whose plain letters are half NULs.
pub fn is_wide(bytes: &[u8]) -> bool {
    bytes.starts_with(&[0xFF, 0xFE]) || bytes.starts_with(&[0xFE, 0xFF]) || unmarked_utf_16(bytes).is_some()
}

/// Reads a file's bytes as text, in the encoding given, or in the one it's found to be in.
pub fn decode(bytes: &[u8], given: Option<&str>) -> Result<Decoded, String> {
    let known = |text: String, encoding: &'static str| Decoded { text, encoding, called: "Unicode", sure: true, others: Vec::new() };
    if let Some(name) = given.filter(|n| !n.is_empty()) {
        if name.eq_ignore_ascii_case("utf-8") {
            return Ok(known(encoding_rs::UTF_8.decode(bytes).0.into_owned(), "UTF-8"));
        }
        let Some(o) = older(name) else {
            return Err(format!("`{name}` isn't an encoding Sepia reads. Give one of: UTF-8, {}.", OLDER.iter().map(|o| o.encoding.name()).collect::<Vec<_>>().join(", ")));
        };
        return Ok(Decoded { text: o.encoding.decode_without_bom_handling(bytes).0.into_owned(), encoding: o.encoding.name(), called: o.called, sure: true, others: Vec::new() });
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        return Ok(known(encoding_rs::UTF_16LE.decode_without_bom_handling(rest).0.into_owned(), "UTF-16LE"));
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        return Ok(known(encoding_rs::UTF_16BE.decode_without_bom_handling(rest).0.into_owned(), "UTF-16BE"));
    }
    match unmarked_utf_16(bytes) {
        Some(1) => return Ok(known(encoding_rs::UTF_16LE.decode_without_bom_handling(bytes).0.into_owned(), "UTF-16LE")),
        Some(_) => return Ok(known(encoding_rs::UTF_16BE.decode_without_bom_handling(bytes).0.into_owned(), "UTF-16BE")),
        None => {}
    }
    let marked = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]);
    let bytes = marked.unwrap_or(bytes);
    if let Ok(text) = std::str::from_utf8(bytes) {
        return Ok(known(text.to_string(), "UTF-8"));
    }
    // UTF-8 with a few bytes damaged, such as a cell cut in the middle of a letter, is still UTF-8: the older encodings
    // hardly ever make its patterns by chance.
    let lossy = String::from_utf8_lossy(bytes);
    let damaged = lossy.matches('\u{FFFD}').count();
    let whole = lossy.chars().filter(|c| !c.is_ascii() && *c != '\u{FFFD}').count();
    if marked.is_some() || whole >= 5 * damaged {
        return Ok(known(lossy.into_owned(), "UTF-8"));
    }

    // Judged by its lines that hold anything but plain letters, so a long English list with one name in it is judged by
    // that name.
    let mut looked: Vec<u8> = Vec::new();
    for line in bytes.split(|b| *b == b'\n').filter(|l| !l.is_ascii()) {
        looked.extend_from_slice(line);
        looked.push(b'\n');
        if looked.len() > LOOKED_AT {
            break;
        }
    }
    let mut read: Vec<(f64, &Older, String)> = Vec::new();
    for o in &OLDER {
        let (text, errors) = o.encoding.decode_without_bom_handling(&looked);
        if errors || read.iter().any(|(_, _, t)| *t == text) {
            continue;
        }
        read.push((looks_like_words(&text, &looked, o), o, text.into_owned()));
    }
    // The likeliest first, and among equals, the one spreadsheets use most.
    read.sort_by(|a, b| b.0.total_cmp(&a.0));
    let Some((best, chosen, _)) = read.first() else {
        let o = &OLDER[0];
        return Ok(Decoded { text: o.encoding.decode_without_bom_handling(bytes).0.into_owned(), encoding: o.encoding.name(), called: o.called, sure: true, others: Vec::new() });
    };
    let next = read.get(1).map_or(0.0, |(score, _, _)| *score);
    let sure = *best >= 0.6 && best - next >= 0.12;
    let mut seen = BTreeSet::new();
    let others = if sure {
        Vec::new()
    } else {
        read.iter()
            .filter(|(score, _, _)| *score >= best - 0.45)
            .map(|(_, o, text)| Reading { encoding: o.encoding.name(), called: o.called, sample: sample(text) })
            .filter(|r| seen.insert(r.sample.clone()))
            .take(4)
            .collect()
    };
    Ok(Decoded { text: chosen.encoding.decode_without_bom_handling(bytes).0.into_owned(), encoding: chosen.encoding.name(), called: chosen.called, sure, others })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What each older encoding is told by: a few lines as a list in it would have.
    #[test]
    fn an_older_encoding_is_told_by_its_words() {
        let cases: &[(&'static Encoding, &str)] = &[
            (encoding_rs::WINDOWS_1252, "Name;Ort\nMüller GmbH;Köln\nWeiß;Düsseldorf\n"),
            (encoding_rs::WINDOWS_1252, "Nom;Société\nÉlodie Brun;Noël & Fils\nLoïc;Façade à Orléans\n"),
            (encoding_rs::WINDOWS_1252, "Nombre;Teléfono\nLucía Peña;Muñoz e Hijos\nIñigo Díaz;Obras Ría\n"),
            (encoding_rs::WINDOWS_1250, "Imię i nazwisko;Firma\nŁukasz Żółć;Świt Sp. z o.o.\nZofia Gęś;Dąb\n"),
            (encoding_rs::WINDOWS_1250, "Jméno;Město\nJiří Dvořák;Plzeň\nŽofie Černá;Ústí\n"),
            (encoding_rs::WINDOWS_1251, "Имя;Компания\nИван Петров;ООО Ромашка\nОльга Сидорова;ИП Сидорова\n"),
            (encoding_rs::KOI8_R, "Имя;Компания\nИван Петров;ООО Ромашка\nОльга Сидорова;ИП Сидорова\n"),
            (encoding_rs::IBM866, "Имя;Компания\nИван Петров;ООО Ромашка\nОльга Сидорова;ИП Сидорова\n"),
            (encoding_rs::WINDOWS_1253, "Όνομα;Εταιρεία\nΓιώργος Παπαδόπουλος;Ήλιος\nΜαρία Νικολάου;Θάλασσα\n"),
            (encoding_rs::WINDOWS_1256, "الاسم;الشركة\nليلى حداد;شركة النور\nعمر سالم;البناء الحديث\n"),
            (encoding_rs::GB18030, "姓名,公司,电话\n王伟,华兴贸易,13800000001\n李娜,东方建筑,13800000002\n"),
            (encoding_rs::SHIFT_JIS, "氏名,会社名,電話,メール\n佐藤花子,青空商事,03-1111-2222,a\n鈴木一郎,富士建設,03,b\n"),
        ];
        for (encoding, text) in cases {
            let (bytes, _, errors) = encoding.encode(text);
            assert!(!errors, "{text}");
            let read = decode(&bytes, None).unwrap();
            assert_eq!(read.text, *text, "{} was read as {}, among {:?}", encoding.name(), read.encoding, read.others);
            assert!(read.sure, "{} isn't sure: {:?}", encoding.name(), read.others);
        }
    }

    #[test]
    fn one_word_two_encodings_could_both_mean_is_shown_to_choose_from() {
        // One name, whose ñ is as good a ń, and nothing else in the file to say which.
        let (bytes, _, _) = encoding_rs::WINDOWS_1252.encode("Name\nMuñoz\n");
        let read = decode(&bytes, None).unwrap();
        assert!(!read.sure);
        assert_eq!(read.text, "Name\nMuñoz\n", "the encoding used most is the first guess");
        let shown: Vec<(&str, &str)> = read.others.iter().map(|r| (r.called, r.sample.as_str())).collect();
        assert!(shown.contains(&("Western European", "Muñoz")) && shown.contains(&("Central European", "Muńoz")), "{shown:?}");
        // Chosen, it's read that way.
        let chosen = decode(&bytes, Some("windows-1250")).unwrap();
        assert!(chosen.sure && chosen.text.contains("Muńoz"));
        assert!(decode(&bytes, Some("morse")).unwrap_err().contains("UTF-8"));
    }

    #[test]
    fn unicode_is_told_with_or_without_its_mark_and_with_a_letter_damaged() {
        let wide: Vec<u8> = "Name\tCity\nÅsa\tOslo\n".encode_utf16().flat_map(u16::to_le_bytes).collect();
        assert_eq!(decode(&wide, None).unwrap().text, "Name\tCity\nÅsa\tOslo\n");
        let mut torn = "Имя;Город\nИван;Омск\n".as_bytes().to_vec();
        torn.truncate(torn.len() - 2);
        let read = decode(&torn, None).unwrap();
        assert_eq!(read.encoding, "UTF-8");
        assert!(read.text.starts_with("Имя;Город\nИван;Омс"), "{}", read.text);
    }

    #[test]
    fn what_cant_be_seen_goes_and_what_a_script_or_an_emoji_needs_stays() {
        assert_eq!(clean("Jose\u{301} Ruiz"), "José Ruiz");
        assert_eq!(clean("Ann\u{a0}Lee\u{200b}"), "Ann Lee");
        assert_eq!(clean("Bo\0 K\u{7}im\r"), "Bo Kim");
        assert_eq!(clean("\u{202e}evil"), "evil");
        assert_eq!(clean("👩\u{200d}👩\u{200d}👧 family"), "👩\u{200d}👩\u{200d}👧 family");
        assert_eq!(clean("می\u{200c}خواهم"), "می\u{200c}خواهم", "Persian needs its joiner");
        assert_eq!(clean("two\nlines\tand a tab"), "two\nlines\tand a tab");
        assert_eq!(compared(" JOSE\u{301}  Ruiz\u{200b} "), "josé ruiz");
        assert_eq!(plain_digits("٠١١/２０２６"), "011/2026");
    }

    #[test]
    fn other_alphabets_are_written_in_latin_letters_and_chinese_is_not() {
        assert_eq!(romanised("Teléfono"), "telefono");
        assert_eq!(romanised("Straße in Köln"), "strasse in koeln");
        assert_eq!(romanised("Дата создания"), "data sozdaniya");
        assert_eq!(romanised("Ёлкин"), "elkin");
        assert_eq!(romanised("Τηλέφωνο"), "tilefono");
        assert_eq!(romanised("İŞLER Şehir"), "isler sehir");
        assert!(cant_be_latin("公司") && cant_be_latin("الشركة") && cant_be_latin("型号 A"));
        assert!(!cant_be_latin("Компания") && !cant_be_latin("Łódź № 5"));
    }
}
