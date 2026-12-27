//! Which records a document names. A contract, an invoice or a letter says who and what it's about in its own words, and
//! this looks for the records those words name: by a number of theirs first, such as an invoice's or a VAT number, then by
//! their name. It works on this machine, without a model, in what `sepia.documents` already keeps.
//!
//! What to look for comes from the model alone:
//! - **a number** is a property searched by its exact value, or one a record is told apart by. One made of letters and
//!   digits counts however it's spaced or hyphenated. One of digits alone has to be long, and written the way the record
//!   has it, so a postcode or an amount isn't a customer number;
//! - **a name** is a record's title, when it's a name of two words or more. The end that says what kind of company it is,
//!   such as GmbH, may be left out if two words are left. One word alone names too many things, and a name two records of a
//!   type share says neither, so neither counts.
//!
//! A property that needs more clearance than its record isn't looked for, since a mention says the document holds it.
//!
//! What's found is only ever a mention (`sepia.document_mentions`), shown to whoever may read both. It's never a link of
//! the document, because that would hide the document from whoever can't read the record.
//!
//! A new document is looked through for every record. After a sync or an action, the records whose name or number is new
//! are looked for in every document there is.

use crate::duplicates::plain_name;
use postgres::Client;
use sepia_ontology::Compiled;
use sepia_ontology::check::Checker;
use sepia_schema::{ident, table};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;

/// Where how far this has looked is kept, in `sepia.settings`.
const LOOKED: &str = "documents_named";
/// The most records of a type looked for. A bigger type isn't looked for yet.
const MOST_RECORDS: i64 = 300_000;
/// How many documents are looked through at a time.
const A_ROUND: i64 = 200;
/// The most records kept for one document, the ones it names first.
const MOST_IN_A_DOCUMENT: usize = 200;
/// The most words a number may be written as, such as `DE 123 456 789`.
const MOST_PARTS: usize = 6;
/// The shortest number looked for: with letters in it, and of digits alone.
const SHORTEST_NUMBER: usize = 4;
const SHORTEST_DIGITS: usize = 6;
/// The fewest letters a name of two words or more has.
const SHORTEST_NAME: usize = 8;
/// The most of a document's own words kept with a mention.
const MOST_SAID: usize = 200;
/// How far back an action's change is looked for again, since one can be saved just after a later one.
const LOOK_BACK: i64 = 1000;

/// The words that say what kind of company a name is, as [`plain_name`] writes them.
const COMPANY_FORMS: &[&str] = &[
    "gmbh", "mbh", "ag", "kg", "kgaa", "ohg", "gbr", "ug", "ev", "eg", "ek", "e", "k", "v", "haftungsbeschrankt", "co", "cie", "se", "ltd", "limited", "llc", "llp", "inc", "incorporated", "corp", "corporation", "company", "plc", "sa",
    "sas", "sarl", "srl", "spa", "bv", "nv", "ab", "as", "asa", "aps", "oy", "oyj", "sl", "lda", "zoo", "sro", "kft", "pty",
];

/// A property looked for in documents.
struct Sought {
    ty: String,
    property: String,
    number: bool,
}

#[derive(Clone)]
struct Named {
    ty: Rc<str>,
    id: Rc<str>,
    property: Rc<str>,
    /// For a number that has to be written as the record has it, how many words that is.
    parts: Option<usize>,
}

/// Every name and number looked for.
#[derive(Default)]
struct Names {
    /// By the number without what's between its letters and digits.
    numbers: HashMap<String, Vec<Named>>,
    /// By the name's first word: the whole name, and whose it is.
    names: HashMap<String, Vec<(Vec<String>, Named)>>,
}

/// One mention, before it's kept.
#[derive(Debug, Clone, PartialEq)]
struct Mention {
    how: &'static str,
    property: String,
    said: String,
    chunk: Option<i32>,
    page: Option<i32>,
}

/// A run of letters and digits in a text, as it's compared, and where it stands.
struct Word {
    plain: String,
    start: usize,
    end: usize,
}

/// What the model names its records by. File records are left out, since a file's name in a document is that file.
fn sought(compiled: &Compiled, checker: &Checker<'_>, threads: &HashSet<String>) -> Vec<Sought> {
    let files: HashSet<String> = sepia_engine::tools::file_types(compiled).into_iter().map(|(ty, _)| ty).collect();
    let mut out = Vec::new();
    for (ty, t) in &compiled.ontology.object_types {
        if files.contains(ty) || threads.contains(ty) {
            continue;
        }
        let read = checker.read_need(ty);
        for (name, p) in &t.properties {
            if p.ty != "string" || !read.covers(&checker.member_need(ty, name)) {
                continue;
            }
            let number = p.search == "exact" || t.identity.iter().any(|key| key.as_slice() == std::slice::from_ref(name));
            if number || *name == t.title {
                out.push(Sought { ty: ty.clone(), property: name.clone(), number });
            }
        }
    }
    out
}

fn words_of(text: &str) -> Vec<Word> {
    let mut out = Vec::new();
    let mut from: Option<usize> = None;
    for (at, c) in text.char_indices().chain(std::iter::once((text.len(), ' '))) {
        match (c.is_alphanumeric(), from) {
            (true, None) => from = Some(at),
            (false, Some(start)) => {
                out.push(Word { plain: plain_name(&text[start..at]).replace(' ', ""), start, end: at });
                from = None;
            }
            _ => {}
        }
    }
    out.retain(|w| !w.plain.is_empty());
    out
}

/// A number as it's looked for, and how many words it must be written as, if it can't be written another way.
fn as_number(value: &str) -> Option<(String, Option<usize>)> {
    let words = words_of(value);
    let plain: String = words.iter().map(|w| w.plain.as_str()).collect();
    let length = plain.chars().count();
    let digits = plain.chars().filter(|c| c.is_ascii_digit()).count();
    if words.len() > MOST_PARTS {
        return None;
    }
    if digits == 0 {
        // An address on the web or for email is as good as a number.
        let address = value.contains('@') || (value.contains('.') && !value.contains(' ') && words.len() > 1);
        return (address && length >= SHORTEST_DIGITS).then_some((plain, Some(words.len())));
    }
    if digits == length {
        return (length >= SHORTEST_DIGITS).then_some((plain, Some(words.len())));
    }
    (length >= SHORTEST_NUMBER).then_some((plain, None))
}

/// The ways a name is looked for: whole, and without the words that say what kind of company it is.
fn as_names(value: &str) -> Vec<Vec<String>> {
    let whole: Vec<String> = words_of(value).into_iter().map(|w| w.plain).collect();
    let mut short = whole.clone();
    while short.last().is_some_and(|w| COMPANY_FORMS.contains(&w.as_str())) {
        short.pop();
    }
    let good = |words: &Vec<String>| words.len() >= 2 && words.iter().map(|w| w.chars().count()).sum::<usize>() >= SHORTEST_NAME && words.iter().any(|w| w.chars().any(char::is_alphabetic));
    let mut out = Vec::new();
    if good(&whole) {
        out.push(whole.clone());
    }
    if short.len() < whole.len() && good(&short) {
        out.push(short);
    }
    out
}

impl Names {
    fn load(client: &mut Client, seeking: &[Sought]) -> Result<Self, postgres::Error> {
        let mut names = Names::default();
        for s in seeking {
            let column = ident(&s.property);
            let rows = client.query(
                &format!("SELECT _id, {column} FROM {} WHERE NOT _source_missing AND {column} IS NOT NULL LIMIT {}", table(&s.ty), MOST_RECORDS + 1),
                &[],
            )?;
            if rows.len() as i64 > MOST_RECORDS {
                continue;
            }
            let (ty, property): (Rc<str>, Rc<str>) = (s.ty.as_str().into(), s.property.as_str().into());
            for row in &rows {
                names.add(s.number, &ty, row.get::<_, &str>(0), &property, row.get::<_, &str>(1));
            }
        }
        for s in seeking.iter().filter(|s| !s.number) {
            let ty: Rc<str> = s.ty.as_str().into();
            let property: Rc<str> = s.property.as_str().into();
            // What a person says it's also called, and what a record merged into it was called.
            let rows = client.query(
                &format!(
                    "SELECT r._id, x.name, x.said FROM (
                         SELECT a.object_id AS id, a.name, true AS said FROM sepia.aliases a WHERE a.object_type = $1
                         UNION SELECT f.into_id, f.record ->> $2, false FROM sepia.folds f WHERE f.object_type = $1 AND f.undone_at IS NULL AND f.record ->> $2 IS NOT NULL) x
                     LEFT JOIN sepia.merges g ON g.object_type = $1 AND g.from_id = x.id JOIN {} r ON r._id = COALESCE(g.into_id, x.id) WHERE NOT r._source_missing",
                    table(&s.ty)
                ),
                &[&s.ty, &s.property],
            )?;
            for row in &rows {
                names.add_other(&ty, row.get::<_, &str>(0), &property, row.get::<_, &str>(1), row.get(2));
            }
        }
        names.leave_out_shared();
        Ok(names)
    }

    /// Another name of a record. One a person gave counts even when it's one word, since they said it means this one.
    fn add_other(&mut self, ty: &Rc<str>, id: &str, property: &Rc<str>, value: &str, said: bool) {
        self.add(false, ty, id, property, value);
        if said && as_names(value).is_empty() {
            let words: Vec<String> = words_of(value).into_iter().map(|w| w.plain).collect();
            if let Some(first) = words.first().cloned() {
                self.names.entry(first).or_default().push((words, Named { ty: ty.clone(), id: id.into(), property: property.clone(), parts: None }));
            }
        }
    }

    fn add(&mut self, number: bool, ty: &Rc<str>, id: &str, property: &Rc<str>, value: &str) {
        let named = |parts| Named { ty: ty.clone(), id: id.into(), property: property.clone(), parts };
        if number {
            if let Some((plain, parts)) = as_number(value) {
                self.numbers.entry(plain).or_default().push(named(parts));
            }
            return;
        }
        for words in as_names(value) {
            self.names.entry(words[0].clone()).or_default().push((words, named(None)));
        }
    }

    /// A name or a number two records of a type share says neither of them.
    fn leave_out_shared(&mut self) {
        let mut whose: HashMap<(Rc<str>, String), HashSet<Rc<str>>> = HashMap::new();
        for (words, n) in self.names.values().flatten() {
            whose.entry((n.ty.clone(), words.join(" "))).or_default().insert(n.id.clone());
        }
        for (plain, all) in &self.numbers {
            for n in all {
                whose.entry((n.ty.clone(), plain.clone())).or_default().insert(n.id.clone());
            }
        }
        for list in self.names.values_mut() {
            list.retain(|(words, n)| whose[&(n.ty.clone(), words.join(" "))].len() == 1);
            // The longest first, so `Kessler Bau Nord` isn't taken for `Kessler Bau`.
            list.sort_by_key(|(words, _)| std::cmp::Reverse(words.len()));
        }
        for (plain, list) in self.numbers.iter_mut() {
            list.retain(|n| whose[&(n.ty.clone(), plain.clone())].len() == 1);
        }
    }

    /// The records a text names, each with the words it's named by, at the first place it is. `found` keeps what earlier
    /// texts of the same document named, and a number wins over a name.
    fn look_in(&self, text: &str, chunk: Option<i32>, page: Option<i32>, found: &mut BTreeMap<(String, String), Mention>) {
        let words = words_of(text);
        let mut keep = |n: &Named, how: &'static str, first: &Word, last: &Word| {
            let key = (n.ty.to_string(), n.id.to_string());
            let better = match found.get(&key) {
                Some(there) => there.how == "name" && how == "number",
                None => found.len() < MOST_IN_A_DOCUMENT,
            };
            if better {
                let said: String = text[first.start..last.end].chars().take(MOST_SAID).collect();
                found.insert(key, Mention { how, property: n.property.to_string(), said, chunk, page });
            }
        };
        let mut at = 0;
        while at < words.len() {
            let mut past = at + 1;
            let mut joined: Vec<(String, usize)> = Vec::new();
            let mut plain = String::new();
            for (n, w) in words[at..].iter().take(MOST_PARTS).enumerate() {
                // A number's parts stand on one line, with little between them.
                if n > 0 && text[words[at + n - 1].end..w.start].chars().any(|c| c == '\n' || c == '|') {
                    break;
                }
                plain.push_str(&w.plain);
                joined.push((plain.clone(), n + 1));
            }
            for (plain, parts) in joined.iter().rev() {
                let Some(list) = self.numbers.get(plain) else { continue };
                let (first, last) = (&words[at], &words[at + parts - 1]);
                if !stands_alone(text, first.start, last.end) {
                    continue;
                }
                for n in list.iter().filter(|n| n.parts.is_none_or(|wanted| wanted == *parts)) {
                    keep(n, "number", first, last);
                    past = past.max(at + parts);
                }
                if past > at + 1 {
                    break;
                }
            }
            let mut longest = 0;
            for (name, n) in self.names.get(&words[at].plain).into_iter().flatten() {
                if name.len() < longest || at + name.len() > words.len() || !name.iter().zip(&words[at..]).all(|(a, b)| *a == b.plain) {
                    continue;
                }
                longest = name.len();
                keep(n, "name", &words[at], &words[at + name.len() - 1]);
            }
            at = past.max(at + longest);
        }
    }
}

/// Whether what's found at a place is a whole number, and not the start or the end of a longer one: `RE-2026-0042` isn't
/// in `RE-2026-0042-2`.
fn stands_alone(text: &str, start: usize, end: usize) -> bool {
    let joins = |c: Option<char>| matches!(c, Some('-' | '/' | '.'));
    let mut after = text[end..].chars();
    let mut before = text[..start].chars().rev();
    let goes_on = joins(after.next()) && after.next().is_some_and(|c| c.is_ascii_digit() || (c.is_alphabetic() && !c.is_lowercase()));
    let began = joins(before.next()) && before.next().is_some_and(|c| c.is_ascii_digit() || (c.is_alphabetic() && !c.is_lowercase()));
    !goes_on && !began
}

/// How far the store has got: the last sync, and the last line of the history.
fn marks(client: &mut Client) -> Result<(i64, i64), postgres::Error> {
    let row = client.query_one("SELECT COALESCE((SELECT max(id) FROM sepia.syncs), 0)::bigint, COALESCE((SELECT max(id) FROM sepia.history), 0)::bigint", &[])?;
    Ok((row.get(0), row.get(1)))
}

/// Looks through what's new: documents that haven't been looked through for every record, and every document for the
/// records whose name or number is new since the last time. It stops between documents once `over`. Returns how many
/// documents it looked through.
pub fn look(client: &mut Client, compiled: &Compiled, over: &dyn Fn() -> bool) -> Result<u64, postgres::Error> {
    let any: bool = client.query_one("SELECT EXISTS (SELECT 1 FROM sepia.documents)", &[])?.get(0);
    if !any {
        return Ok(0);
    }
    let checker = Checker::new(&compiled.ontology, compiled.bindings.as_ref(), &compiled.profiles);
    let threads: HashSet<String> = client.query("SELECT DISTINCT thread_type FROM sepia.email_messages", &[])?.iter().map(|r| r.get(0)).collect();
    let seeking = sought(compiled, &checker, &threads);
    if seeking.is_empty() {
        return Ok(0);
    }
    // Read before the names are, so what changes meanwhile is looked for the next time.
    let (sync, through) = marks(client)?;
    let kept: Option<Value> = client.query_opt("SELECT value FROM sepia.settings WHERE key = $1", &[&LOOKED])?.map(|r| r.get(0));
    let before = kept.as_ref().filter(|k| k["version"] == json!(compiled.version)).map(|k| (k["sync"].as_i64().unwrap_or(0), k["through"].as_i64().unwrap_or(0)));
    let mut names: Option<Names> = None;
    let mut looked = 0;
    match before {
        // Another model names its records by other things.
        None => {
            client.execute("UPDATE sepia.documents SET named_at = NULL WHERE named_at IS NOT NULL", &[])?;
        }
        Some((s, t)) if s < sync || t < through => {
            let (types, properties): (Vec<&str>, Vec<&str>) = seeking.iter().map(|s| (s.ty.as_str(), s.property.as_str())).unzip();
            let changed: HashSet<(String, String)> = client
                .query(
                    "SELECT DISTINCT h.object_type, h.object_id FROM sepia.history h
                     WHERE (h.sync_id > $1 OR (h.sync_id IS NULL AND h.id > $2)) AND (h.object_type, h.property) IN (SELECT * FROM unnest($3::text[], $4::text[]))",
                    &[&s, &(t - LOOK_BACK), &types, &properties],
                )?
                .iter()
                .map(|r| (r.get(0), r.get(1)))
                .collect();
            if !changed.is_empty() {
                let all = Names::load(client, &seeking)?;
                let (types, ids): (Vec<&str>, Vec<&str>) = changed.iter().map(|(t, i)| (t.as_str(), i.as_str())).unzip();
                client.execute(
                    "DELETE FROM sepia.document_mentions m USING unnest($1::text[], $2::text[]) AS r (t, i) WHERE m.object_type = r.t AND m.object_id = r.i AND m.state = 'found'",
                    &[&types, &ids],
                )?;
                let mut after = String::new();
                loop {
                    if over() {
                        // Nothing is marked, so all of these are looked for again.
                        return Ok(looked);
                    }
                    let documents: Vec<String> =
                        client.query(&format!("SELECT id FROM sepia.documents WHERE named_at IS NOT NULL AND id > $1 ORDER BY id LIMIT {A_ROUND}"), &[&after])?.iter().map(|r| r.get(0)).collect();
                    let Some(last) = documents.last().cloned() else { break };
                    look_through(client, &all, &documents, Some(&changed))?;
                    looked += documents.len() as u64;
                    after = last;
                }
                names = Some(all);
            }
        }
        Some(_) => {}
    }
    client.execute(
        "INSERT INTO sepia.settings (key, value) VALUES ($1, $2) ON CONFLICT (key) DO UPDATE SET value = EXCLUDED.value WHERE sepia.settings.value IS DISTINCT FROM EXCLUDED.value",
        &[&LOOKED, &json!({ "version": compiled.version, "sync": sync, "through": through })],
    )?;
    while !over() {
        let documents: Vec<String> = client.query(&format!("SELECT id FROM sepia.documents WHERE named_at IS NULL ORDER BY created_at DESC, id LIMIT {A_ROUND}"), &[])?.iter().map(|r| r.get(0)).collect();
        if documents.is_empty() {
            break;
        }
        if names.is_none() {
            names = Some(Names::load(client, &seeking)?);
        }
        look_through(client, names.as_ref().expect("it was just loaded"), &documents, None)?;
        looked += documents.len() as u64;
    }
    Ok(looked)
}

/// Looks through these documents and keeps what they name. With `only`, for those records alone, beside what's kept.
fn look_through(client: &mut Client, names: &Names, documents: &[String], only: Option<&HashSet<(String, String)>>) -> Result<(), postgres::Error> {
    let mut found: HashMap<String, BTreeMap<(String, String), Mention>> = HashMap::new();
    for row in client.query("SELECT id, concat_ws(E'\\n', title, regexp_replace(filename, '\\.[A-Za-z0-9]{1,5}$', '')) FROM sepia.documents WHERE id = ANY($1)", &[&documents])? {
        names.look_in(row.get(1), None, None, found.entry(row.get(0)).or_default());
    }
    for row in client.query("SELECT document_id, chunk_index, page, text FROM sepia.document_chunks WHERE document_id = ANY($1) ORDER BY document_id, chunk_index", &[&documents])? {
        names.look_in(row.get(3), Some(row.get(1)), Some(row.get(2)), found.entry(row.get(0)).or_default());
    }
    let mut txn = client.transaction()?;
    if only.is_none() {
        txn.execute("DELETE FROM sepia.document_mentions WHERE document_id = ANY($1) AND state = 'found'", &[&documents])?;
    }
    let insert = txn.prepare(
        "INSERT INTO sepia.document_mentions (document_id, object_type, object_id, how, property, said, chunk_index, page)
         SELECT $1, $2, $3, $4, $5, $6, $7, $8 WHERE EXISTS (SELECT 1 FROM sepia.documents WHERE id = $1)
           AND NOT EXISTS (SELECT 1 FROM sepia.document_links l WHERE l.document_id = $1 AND l.object_type = $2 AND l.object_id = $3)
         ON CONFLICT (document_id, object_type, object_id) DO UPDATE SET
           how = EXCLUDED.how, property = EXCLUDED.property, said = EXCLUDED.said, chunk_index = EXCLUDED.chunk_index, page = EXCLUDED.page",
    )?;
    for (document, records) in &found {
        for ((ty, id), m) in records {
            if only.is_none_or(|only| only.contains(&(ty.clone(), id.clone()))) {
                txn.execute(&insert, &[document, ty, id, &m.how, &m.property, &m.said, &m.chunk, &m.page])?;
            }
        }
    }
    txn.execute("UPDATE sepia.documents SET named_at = now() WHERE id = ANY($1) AND named_at IS NULL", &[&documents])?;
    txn.commit()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(numbers: &[(&str, &str)], called: &[(&str, &str)]) -> Names {
        let mut names = Names::default();
        for (number, list) in [(true, numbers), (false, called)] {
            for (record, value) in list {
                let (ty, id) = record.split_once('/').unwrap();
                names.add(number, &ty.into(), id, &(if number { "number" } else { "name" }).into(), value);
            }
        }
        names.leave_out_shared();
        names
    }

    fn named(names: &Names, text: &str) -> Vec<String> {
        let mut found = BTreeMap::new();
        names.look_in(text, Some(0), Some(1), &mut found);
        found.into_iter().map(|((ty, id), m)| format!("{ty}/{id} by {} `{}`", m.how, m.said)).collect()
    }

    #[test]
    fn a_number_counts_however_its_spaced_and_never_as_part_of_another() {
        let known = names(&[("Invoice/1", "RE-2026-0042"), ("Firm/7", "DE123456789"), ("Order/3", "20261188"), ("Part/9", "4711"), ("Person/2", "a.kern@kessler-bau.example")], &[]);
        assert_eq!(named(&known, "zur Rechnung RE-2026-0042 vom Mai"), ["Invoice/1 by number `RE-2026-0042`"]);
        assert_eq!(named(&known, "Rechnung RE 2026/0042."), ["Invoice/1 by number `RE 2026/0042`"]);
        assert_eq!(named(&known, "USt-IdNr.: DE 123 456 789"), ["Firm/7 by number `DE 123 456 789`"]);
        assert_eq!(named(&known, "Bestellung 20261188, 3 Paletten"), ["Order/3 by number `20261188`"]);
        assert_eq!(named(&known, "Antwort an A.Kern@Kessler-Bau.example bitte"), ["Person/2 by number `A.Kern@Kessler-Bau.example`"]);
        for not in ["RE-2026-0042-2", "RE-2026-00421", "2026 1188", "80469 München, 4711 Euro", "RE | 2026 | 0042", "RE-2026\n0042"] {
            assert_eq!(named(&known, not), Vec::<String>::new(), "{not}");
        }
    }

    #[test]
    fn a_name_counts_whole_with_or_without_its_company_form_and_the_longest_wins() {
        let known = names(
            &[],
            &[("Firm/1", "Kessler Bau GmbH & Co. KG"), ("Firm/2", "Kessler Bau Nord GmbH"), ("Firm/3", "Müller"), ("Firm/4", "Alpen Holz AG"), ("Firm/5", "Alpen Holz GmbH"), ("Person/6", "Jana Weiß")],
        );
        assert_eq!(named(&known, "zwischen der Kessler Bau GmbH & Co. KG und"), ["Firm/1 by name `Kessler Bau GmbH & Co. KG`"]);
        assert_eq!(named(&known, "KESSLER BAU, München"), ["Firm/1 by name `KESSLER BAU`"]);
        assert_eq!(named(&known, "die Kessler Bau Nord GmbH"), ["Firm/2 by name `Kessler Bau Nord GmbH`"]);
        assert_eq!(named(&known, "gez. Jana Weiss"), ["Person/6 by name `Jana Weiss`"]);
        // One word names too much, and a name two share without its form says neither.
        assert_eq!(named(&known, "Herr Müller liefert Alpen Holz"), Vec::<String>::new());
        assert_eq!(named(&known, "Alpen Holz AG"), ["Firm/4 by name `Alpen Holz AG`"]);
    }

    #[test]
    fn a_number_says_more_than_a_name() {
        let mut known = names(&[("Firm/1", "DE123456789")], &[]);
        known.add(false, &"Firm".into(), "1", &"name".into(), "Kessler Bau GmbH");
        assert_eq!(named(&known, "Kessler Bau GmbH, DE123456789"), ["Firm/1 by number `DE123456789`"]);
    }
}
