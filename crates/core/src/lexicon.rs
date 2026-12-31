//! The words of `lexicon.txt`, which says what's in it: what a column, a file or a value is called in Spanish, French,
//! Italian, Portuguese, Dutch, Polish and Russian, and the words of totals, codes and months.
//! Adding a language is adding its words there.

use std::collections::HashMap;
use std::sync::OnceLock;

/// The parts of the file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Part {
    Fields,
    Types,
    Values,
    Words,
    Months,
}

/// Each word, as [`key`] writes it, with what it stands for and whether it counts only as a whole header.
type Entries = HashMap<(Part, String), (&'static str, bool)>;

const FILE: &str = include_str!("lexicon.txt");

/// A word or a phrase as it's looked up: in Latin letters where it can be, without case, accents, spaces or marks. So
/// `Teléfono`, `TELEFONO` and `telefono` are the same, and so are `E-Mail` and `email`.
pub fn key(text: &str) -> String {
    crate::text::romanised(text).to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect()
}

/// The file's lines: the part each is in, what it stands for, and its words.
fn lines() -> impl Iterator<Item = (Part, &'static str, &'static str)> {
    let mut part = Part::Fields;
    FILE.lines().filter_map(move |line| {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            return None;
        }
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            part = match name {
                "types" => Part::Types,
                "values" => Part::Values,
                "words" => Part::Words,
                "months" => Part::Months,
                _ => Part::Fields,
            };
            return None;
        }
        line.split_once(':').map(|(stands_for, words)| (part, stands_for.trim(), words))
    })
}

fn entries() -> &'static Entries {
    static ENTRIES: OnceLock<Entries> = OnceLock::new();
    ENTRIES.get_or_init(|| {
        let mut out = Entries::new();
        for (part, stands_for, words) in lines() {
            for word in words.split(',').map(str::trim).filter(|w| !w.is_empty()) {
                let (word, alone) = word.strip_prefix('=').map_or((word, false), |w| (w, true));
                out.entry((part, key(word))).or_insert((stands_for, alone));
            }
        }
        out
    })
}

/// What a word stands for in a part of the file, if it's there. `whole` says it's all there is, such as a whole header.
pub fn find(part: Part, word: &str, whole: bool) -> Option<&'static str> {
    entries().get(&(part, key(word))).filter(|(_, alone)| whole || !alone).map(|(stands_for, _)| *stands_for)
}

/// Whether a word is one of those `[words]` lists under a name, such as `total`.
pub fn is(name: &str, word: &str) -> bool {
    // A word may be under more than one name there, such as `nie`, which is both `not` and `no` in Polish.
    static LISTS: OnceLock<HashMap<&'static str, Vec<String>>> = OnceLock::new();
    let lists = LISTS.get_or_init(|| {
        let mut out: HashMap<&'static str, Vec<String>> = HashMap::new();
        for (_, name, words) in lines().filter(|(part, _, _)| *part == Part::Words) {
            out.entry(name).or_default().extend(words.split(',').map(key).filter(|w| !w.is_empty()));
        }
        out
    });
    let said = key(word);
    !said.is_empty() && lists.get(name).is_some_and(|l| l.contains(&said))
}

/// The month a word names, from 1, written out or cut short to three letters or more, such as `Nov`, `dez.` or `нояб`.
pub fn month(word: &str) -> Option<i64> {
    let said = key(word);
    if let Some((n, _)) = entries().get(&(Part::Months, said.clone())) {
        return n.parse().ok();
    }
    if said.chars().count() < 3 {
        return None;
    }
    let mut found = None;
    for ((part, name), (n, _)) in entries() {
        if *part == Part::Months && name.starts_with(&said) {
            if found.is_some_and(|f| f != *n) {
                return None;
            }
            found = Some(*n);
        }
    }
    found?.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_word_stands_for_two_things() {
        let mut seen: HashMap<(Part, String), &str> = HashMap::new();
        let mut twice = Vec::new();
        for (part, stands_for, words) in lines().filter(|(p, _, _)| *p != Part::Words) {
            for word in words.split(',').map(|w| w.trim().trim_start_matches('=')) {
                assert!(!key(word).is_empty(), "{word:?} says nothing");
                if let Some(other) = seen.insert((part, key(word)), stands_for).filter(|o| *o != stands_for) {
                    twice.push(format!("{word} is both {other} and {stands_for}"));
                }
            }
        }
        assert!(twice.is_empty(), "{twice:#?}");
    }

    #[test]
    fn a_word_is_found_however_its_written_and_a_risky_one_only_alone() {
        for (word, field) in [("TELÉFONO", "phone"), ("Teléfono", "phone"), ("Razón Social", "company"), ("Numéro de téléphone", "phone"), ("Partita IVA", "vat_id"), ("Data de Nascimento", "birthday"), ("Telefoonnummer", "phone"), ("Źródło", "source"), ("Дата создания", "created"), ("Компания", "company")] {
            assert_eq!(find(Part::Fields, word, true), Some(field), "{word}");
        }
        assert_eq!(find(Part::Fields, "Nombre", true), Some("name"));
        assert_eq!(find(Part::Fields, "Nombre", false), None, "beside other words it's a count in French");
        assert_eq!(find(Part::Fields, "Estado", true), None, "it's a status or a state");
        assert_eq!(find(Part::Types, "клиенты", true), Some("customer"));
        assert_eq!(find(Part::Values, "В работе", true), Some("in_progress"));
        assert!(is("total", "ИТОГО:") && is("total", "合计") && !is("total", "Totalenergies"));
    }

    #[test]
    fn a_month_is_read_in_full_or_cut_short_when_only_one_fits() {
        for (word, month_is) in [("Nov", 11), ("november", 11), ("Dez.", 12), ("mär", 3), ("ene", 1), ("août", 8), ("lug", 7), ("out", 10), ("mei", 5), ("listopada", 11), ("ноября", 11), ("мая", 5), ("янв", 1), ("نوفمبر", 11)] {
            assert_eq!(month(word), Some(month_is), "{word}");
        }
        assert_eq!(month("jui"), None, "June or July");
        assert_eq!(month("Mon"), None);
    }
}
