//! Possible matches across types: a record of one type that may be about a record of another, such as a list entry and
//! a company, suggested after a sync for a person to confirm or reject in Decisions. A confirmed one becomes a link between the two, which screening then follows like any other. They're
//! worked out here, from the store, without a model, after the sync has committed.
//!
//! Where to look comes from the model and its bindings alone, never from what a business is: a `one` link that a
//! binding matches `on` an identifier of its target (a property searched by exact value), declared on a type whose title
//! is a name, to a type whose title is a name too. The binding links the two when the identifiers are the same. Here,
//! a record whose links are all empty is compared with the target's records:
//! - **the names** are the two titles, compared word by word with case, accents, punctuation and the common ways one
//!   alphabet is written in another left out (`ks` and `x`, `v` and `w`, `ou` and `u`, doubled letters, and so on), so
//!   that a transliterated name or a misspelt one still matches. Words of three letters or fewer, such as a company's
//!   form, only count when the name has no longer word;
//! - **the identifier** is the one the link matches on, compared with each of the source record's identifiers of the
//!   same shape (as long, and digits or not). Two that are the same but for one digit, or two digits the wrong way
//!   round, are similar. Two of the same shape that differ more say these are two, and they aren't suggested.
//!
//! What's kept says what matched, never a value, with a weight for each, so the engine works out the score from what a
//! reader may read. A pair a person rejected is never suggested again, a confirmed one stays a link, and a suggestion
//! that no longer holds is marked gone.

use crate::duplicates::{names_compare, other_names, plain_identifier, plain_name};
use postgres::Client;
use sepia_ontology::Compiled;
use sepia_ontology::model::{Bindings, ObjectType};
use sepia_schema::merges::{SUGGEST_AT, score};
use sepia_schema::{ident, table};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

/// The most records of either type compared. A bigger type isn't looked at yet.
const MOST_RECORDS: i64 = 100_000;
/// A block shared by more records than this says nothing about any two of them.
const MOST_IN_A_BLOCK: usize = 200;
/// The most suggestions kept for one link.
const MOST_SUGGESTED: usize = 2_000;
/// An identifier shorter than this, in letters and digits, matches too much by chance.
const SHORTEST_IDENTIFIER: usize = 5;
/// How sure each kind of match alone makes Sepia.
const SAME_IDENTIFIER: f64 = 0.9;
const SIMILAR_IDENTIFIER: f64 = 0.6;
const NAME_WEIGHT: f64 = 0.7;
/// Names less alike than this don't count as a match.
const NAMES_ALIKE: f64 = 0.8;

/// A link worth matching across: declared on `from`, to `to`, matched by its binding on `on`.
#[derive(Debug, Clone, PartialEq)]
pub struct Across {
    pub from: String,
    pub link: String,
    pub to: String,
    pub on: String,
}

fn named(t: &ObjectType) -> bool {
    t.properties.get(&t.title).is_some_and(|p| p.ty == "string" && p.search != "exact")
}

/// The links a person may confirm a match across, from the model and its bindings.
pub fn links_across(compiled: &Compiled, bindings: &Bindings) -> Vec<Across> {
    let types = &compiled.ontology.object_types;
    let mut out: Vec<Across> = Vec::new();
    for binding in &bindings.bindings {
        let Some(from) = types.get(&binding.object_type) else { continue };
        if !named(from) {
            continue;
        }
        for (name, lb) in &binding.links {
            let Some(on) = &lb.on else { continue };
            let Some(link) = from.links.get(name) else { continue };
            let Some(to) = types.get(&link.to) else { continue };
            if link.cardinality != "one" || !named(to) || to.properties.get(on).is_none_or(|p| p.search != "exact") {
                continue;
            }
            let across = Across { from: binding.object_type.clone(), link: name.clone(), to: link.to.clone(), on: on.clone() };
            if !out.contains(&across) {
                out.push(across);
            }
        }
    }
    out
}

/// One word of a name, written the way it'd be written whichever alphabet it came from.
pub fn folded_word(word: &str) -> String {
    let mut w = word.replace("ch", "\u{1}");
    for (from, to) in [("x", "ks"), ("ph", "f"), ("th", "t"), ("kh", "h"), ("ck", "k"), ("q", "k"), ("c", "k"), ("w", "v"), ("ou", "u"), ("oo", "u"), ("y", "i"), ("j", "i")] {
        w = w.replace(from, to);
    }
    let w = w.replace('\u{1}', "ch");
    let mut out = String::new();
    for c in w.chars() {
        if !out.ends_with(c) {
            out.push(c);
        }
    }
    out
}

fn edits(a: &[char], b: &[char]) -> usize {
    let mut previous: Vec<usize> = (0..=b.len()).collect();
    let mut current = vec![0; b.len() + 1];
    for (i, ca) in a.iter().enumerate() {
        current[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let swap = if ca == cb { 0 } else { 1 };
            current[j + 1] = (previous[j] + swap).min(previous[j + 1] + 1).min(current[j] + 1);
        }
        std::mem::swap(&mut previous, &mut current);
    }
    previous[b.len()]
}

fn word_alike(a: &str, b: &str) -> f64 {
    if a == b {
        return 1.0;
    }
    let (short, long) = if a.len() <= b.len() { (a, b) } else { (b, a) };
    if short.len() >= 3 && long.starts_with(short) {
        return 0.9;
    }
    let (x, y): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    1.0 - edits(&x, &y) as f64 / x.len().max(y.len()) as f64
}

/// How alike two names are, from 0 to 1, as plain names: each longer word of the name with fewer words, against its
/// closest word in the other, and the least alike of those.
pub fn names_alike(a: &str, b: &str) -> f64 {
    let words = |s: &str| s.split(' ').filter(|w| !w.is_empty()).map(folded_word).collect::<Vec<_>>();
    let (wa, wb) = (words(a), words(b));
    if wa.is_empty() || wb.is_empty() {
        return 0.0;
    }
    let (short, long) = if wa.len() <= wb.len() { (wa, wb) } else { (wb, wa) };
    let longer: Vec<&String> = short.iter().filter(|w| w.chars().count() >= 4).collect();
    let counted: Vec<&String> = if longer.is_empty() { short.iter().collect() } else { longer };
    counted.iter().map(|w| long.iter().map(|u| word_alike(w, u)).fold(0.0, f64::max)).fold(1.0, f64::min)
}

/// How two identifiers of the same shape compare: the same, the same but for one character or two the wrong way
/// round, or different. Nothing if they aren't of the same shape, so they can't be compared.
pub fn identifiers_compare(a: &str, b: &str) -> Option<&'static str> {
    let digits = |s: &str| s.chars().all(|c| c.is_ascii_digit());
    if a.len() != b.len() || a.len() < SHORTEST_IDENTIFIER || digits(a) != digits(b) {
        return None;
    }
    if a == b {
        return Some("same");
    }
    let (x, y): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let differ: Vec<usize> = (0..x.len()).filter(|&i| x[i] != y[i]).collect();
    let similar = differ.len() == 1 || (differ.len() == 2 && differ[1] == differ[0] + 1 && x[differ[0]] == y[differ[1]] && x[differ[1]] == y[differ[0]]);
    Some(if similar { "similar" } else { "different" })
}

/// The identifiers in a value, as they're compared: each word of letters and digits, and each run of digits in one.
fn identifier_words(value: &str) -> Vec<String> {
    let mut out = Vec::new();
    for word in plain_name(value).split(' ').filter(|w| !w.is_empty()) {
        let word: String = word.chars().filter(|c| c.is_alphanumeric()).collect();
        let mut run = String::new();
        for c in word.chars().chain(std::iter::once(' ')) {
            if c.is_ascii_digit() {
                run.push(c);
            } else {
                if run.len() >= SHORTEST_IDENTIFIER && run != word {
                    out.push(run.clone());
                }
                run.clear();
            }
        }
        out.push(word);
    }
    out
}

struct Source {
    id: String,
    name: String,
    /// What else people said it's called, as plain names.
    also: Vec<String>,
    /// Each exact-searched property, with its identifiers.
    identifiers: Vec<(String, Vec<String>)>,
}

struct Target {
    id: String,
    name: String,
    also: Vec<String>,
    on: String,
}

/// What a source record and a target record share, as reasons with their weights, or nothing if they aren't alike.
fn reasons(a: &Across, from_title: &str, to_title: &str, s: &Source, t: &Target) -> Option<(f64, Vec<Value>)> {
    let mut out = Vec::new();
    let mut identifier: Option<(&'static str, &str)> = None;
    let mut differ = false;
    for (property, words) in &s.identifiers {
        for word in words {
            match identifiers_compare(word, &t.on) {
                Some("same") => identifier = Some(("same", property)),
                Some("similar") if identifier.is_none_or(|(how, _)| how != "same") => identifier = Some(("similar", property)),
                Some("different") => differ = true,
                _ => {}
            }
        }
    }
    // Identifiers that could be compared and never matched say these are two.
    if differ && identifier.is_none() {
        return None;
    }
    if let Some((how, property)) = identifier {
        let weight = if how == "same" { SAME_IDENTIFIER } else { SIMILAR_IDENTIFIER };
        out.push(json!({ "kind": "identifier", "from": property, "to": a.on, "how": how, "weight": weight }));
    }
    if let Some((how, alike)) = names_compare((&s.name, &s.also), (&t.name, &t.also), names_alike, NAMES_ALIKE) {
        out.push(json!({ "kind": "name", "from": from_title, "to": to_title, "how": how, "alike": alike, "weight": NAME_WEIGHT * alike }));
    }
    let s = score(out.iter().filter_map(|r| r["weight"].as_f64()));
    (s >= SUGGEST_AT).then_some((s, out))
}

/// Every name a record has, in one.
fn every_name(name: &str, also: &[String]) -> String {
    std::iter::once(name).chain(also.iter().map(String::as_str)).collect::<Vec<_>>().join(" ")
}

/// The words a record is looked up by: the start of each longer word of its name, and its identifiers' digits in order,
/// so two digits the wrong way round still meet.
fn blocks_of(name: &str, identifiers: &[String]) -> HashSet<String> {
    let mut keys = HashSet::new();
    for word in name.split(' ').map(folded_word).filter(|w| w.chars().count() >= 3) {
        keys.insert(format!("n:{}", word.chars().take(4).collect::<String>()));
    }
    for id in identifiers.iter().filter(|i| i.len() >= SHORTEST_IDENTIFIER) {
        let mut sorted: Vec<char> = id.chars().collect();
        sorted.sort_unstable();
        keys.insert(format!("i:{}", sorted.into_iter().collect::<String>()));
    }
    keys
}

fn suggest_across(client: &mut Client, compiled: &Compiled, a: &Across, sync: Option<i64>) -> Result<Value, Box<dyn std::error::Error>> {
    let types = &compiled.ontology.object_types;
    let (from, to) = (&types[&a.from], &types[&a.to]);
    for ty in [&a.from, &a.to] {
        let there: Option<String> = client.query_one("SELECT to_regclass($1)::text", &[&table(ty)])?.get(0);
        if there.is_none() {
            return Ok(json!({ "records": 0 }));
        }
    }
    let exact: Vec<&String> = from.properties.iter().filter(|(_, p)| p.search == "exact" && matches!(p.ty.as_str(), "string" | "integer")).map(|(n, _)| n).collect();
    // A record already linked to anything it could be about isn't matched again.
    let one_links: Vec<String> = from.links.iter().filter(|(_, l)| l.cardinality == "one").map(|(n, _)| n.clone()).collect();
    let mut columns = vec!["s._id".to_string(), format!("CAST(s.{} AS text)", ident(&from.title))];
    columns.extend(exact.iter().map(|p| format!("CAST(s.{} AS text)", ident(p))));
    let sources = client.query(
        &format!(
            "SELECT {} FROM {} s WHERE NOT s._source_missing
               AND NOT EXISTS (SELECT 1 FROM sepia.links l WHERE l.from_type = $1 AND l.from_id = s._id AND l.link = ANY($2))
             ORDER BY s._id LIMIT {}",
            columns.join(", "),
            table(&a.from),
            MOST_RECORDS + 1
        ),
        &[&a.from, &one_links],
    )?;
    let targets = client.query(
        &format!(
            "SELECT t._id, CAST(t.{} AS text), CAST(t.{} AS text) FROM {} t WHERE NOT t._source_missing ORDER BY t._id LIMIT {}",
            ident(&to.title),
            ident(&a.on),
            table(&a.to),
            MOST_RECORDS + 1
        ),
        &[],
    )?;
    if sources.len() as i64 > MOST_RECORDS || targets.len() as i64 > MOST_RECORDS {
        return Ok(json!({ "compared": format!("nothing: one side has more than {MOST_RECORDS} records, which isn't compared yet") }));
    }
    let text = |row: &postgres::Row, i: usize| row.get::<_, Option<String>>(i).unwrap_or_default();
    let (mut also_from, mut also_to) = (other_names(client, &a.from)?, other_names(client, &a.to)?);
    let sources: Vec<Source> = sources
        .iter()
        .map(|row| Source {
            id: row.get(0),
            name: plain_name(&text(row, 1)),
            also: also_from.remove(row.get::<_, &str>(0)).unwrap_or_default(),
            identifiers: exact.iter().enumerate().map(|(i, p)| ((*p).clone(), identifier_words(&text(row, 2 + i)))).collect(),
        })
        .collect();
    let targets: Vec<Target> = targets.iter().map(|row| Target { id: row.get(0), name: plain_name(&text(row, 1)), also: also_to.remove(row.get::<_, &str>(0)).unwrap_or_default(), on: plain_identifier(&text(row, 2)) }).collect();

    let mut by_block: HashMap<String, Vec<usize>> = HashMap::new();
    for (j, t) in targets.iter().enumerate() {
        for key in blocks_of(&every_name(&t.name, &t.also), std::slice::from_ref(&t.on)) {
            by_block.entry(key).or_default().push(j);
        }
    }
    let mut settled: HashSet<(String, String)> = HashSet::new();
    for row in client.query("SELECT from_id, to_id FROM sepia.matches WHERE from_type = $1 AND link = $2 AND state IN ('rejected', 'confirmed')", &[&a.from, &a.link])? {
        settled.insert((row.get(0), row.get(1)));
    }
    let mut found: Vec<(String, String, f64, Value)> = Vec::new();
    let mut compared = 0usize;
    for s in &sources {
        let all: Vec<String> = s.identifiers.iter().flat_map(|(_, w)| w.iter().cloned()).collect();
        let mut near: HashSet<usize> = HashSet::new();
        for key in blocks_of(&every_name(&s.name, &s.also), &all) {
            if let Some(members) = by_block.get(&key).filter(|m| m.len() <= MOST_IN_A_BLOCK) {
                near.extend(members.iter().copied());
            }
        }
        let mut near: Vec<usize> = near.into_iter().collect();
        near.sort_unstable();
        for j in near {
            let t = &targets[j];
            compared += 1;
            if settled.contains(&(s.id.clone(), t.id.clone())) {
                continue;
            }
            if let Some((sc, why)) = reasons(a, &from.title, &to.title, s, t) {
                found.push((s.id.clone(), t.id.clone(), sc, Value::Array(why)));
            }
        }
    }
    found.sort_by(|x, y| y.2.total_cmp(&x.2).then_with(|| x.0.cmp(&y.0)).then_with(|| x.1.cmp(&y.1)));
    found.truncate(MOST_SUGGESTED);

    let mut txn = client.transaction()?;
    txn.batch_execute("CREATE TEMP TABLE found_matches (from_id text, to_id text, score real, reasons text) ON COMMIT DROP;")?;
    let insert = txn.prepare("INSERT INTO found_matches VALUES ($1, $2, $3, $4)")?;
    for (f, t, s, why) in &found {
        txn.execute(&insert, &[f, t, &(*s as f32), &why.to_string()])?;
    }
    let new: i64 = txn
        .query_one(
            "SELECT count(*) FROM found_matches f WHERE NOT EXISTS (SELECT 1 FROM sepia.matches m WHERE m.from_type = $1 AND m.link = $2 AND m.from_id = f.from_id AND m.to_id = f.to_id AND m.state = 'open')",
            &[&a.from, &a.link],
        )?
        .get(0);
    txn.execute(
        "INSERT INTO sepia.matches (from_type, link, from_id, to_type, to_id, score, reasons, found_sync, seen_sync)
         SELECT $1, $2, from_id, $3, to_id, score, reasons::jsonb, $4, $4 FROM found_matches
         ON CONFLICT (from_type, link, from_id, to_id) DO UPDATE
             SET score = EXCLUDED.score, reasons = EXCLUDED.reasons, seen_sync = EXCLUDED.seen_sync,
                 state = 'open', found_at = CASE WHEN sepia.matches.state = 'gone' THEN now() ELSE sepia.matches.found_at END
             WHERE sepia.matches.state IN ('open', 'gone')",
        &[&a.from, &a.link, &a.to, &sync],
    )?;
    // A suggestion that no longer holds, because the two changed, one is gone, or the source record is linked now.
    let gone = txn.execute(
        "UPDATE sepia.matches m SET state = 'gone' WHERE m.from_type = $1 AND m.link = $2 AND m.state = 'open'
           AND NOT EXISTS (SELECT 1 FROM found_matches f WHERE f.from_id = m.from_id AND f.to_id = m.to_id)",
        &[&a.from, &a.link],
    )?;
    txn.commit()?;
    Ok(json!({ "records": sources.len(), "targets": targets.len(), "compared": compared, "open": found.len(), "new": new, "gone": gone }))
}

/// Suggests possible matches across each link worth matching across, after sync `sync`, and says what it found. A
/// failure is said, and the sync still stands: the next one tries again.
pub fn suggest(client: &mut Client, compiled: &Compiled, bindings: &Bindings, sync: Option<i64>) -> Value {
    let across = links_across(compiled, bindings);
    if across.is_empty() {
        return json!({});
    }
    let there: bool = client.query_one("SELECT to_regclass('sepia.matches') IS NOT NULL", &[]).map(|r| r.get(0)).unwrap_or(false);
    if !there {
        return json!({ "problem": "The store has no table for possible matches yet. Upgrade it with `sepia-engine migrate`." });
    }
    let mut out = serde_json::Map::new();
    for a in &across {
        let found = suggest_across(client, compiled, a, sync).unwrap_or_else(|e| json!({ "problem": format!("Possible matches weren't worked out: {e}") }));
        out.insert(format!("{}.{}", a.from, a.link), found);
    }
    Value::Object(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transliterated_and_misspelt_names_match() {
        let alike = |a: &str, b: &str| names_alike(&plain_name(a), &plain_name(b));
        assert!(alike("Alexander Wolkow", "Aleksandr Petrovich VOLKOV") >= NAMES_ALIKE);
        assert!(alike("Thalassa Navigation Inc.", "TALASSA NAVIGATION INCORPORATED") >= NAMES_ALIKE);
        assert!(alike("AL NOUR", "AL-NOOR") >= NAMES_ALIKE);
        assert!(alike("Ivan Sokolov", "Ivan SOKOLOV") >= NAMES_ALIKE);
        assert!(alike("Persis Shipping Ltd", "Delos Shipping Ltd") < NAMES_ALIKE);
        assert!(alike("Severo Shipping LLC", "Sirius Shipping LLC") < NAMES_ALIKE);
        assert!(alike("Sergei KUZNETSOV", "Nikos Papadakis") < NAMES_ALIKE);
    }

    #[test]
    fn identifiers_of_one_shape_compare() {
        assert_eq!(identifiers_compare("9123456", "9123456"), Some("same"));
        assert_eq!(identifiers_compare("9123456", "9124356"), Some("similar"));
        assert_eq!(identifiers_compare("9123456", "9123457"), Some("similar"));
        assert_eq!(identifiers_compare("9123456", "9654321"), Some("different"));
        assert_eq!(identifiers_compare("9123456", "nkav3lp9gtm2yk"), None);
        assert_eq!(identifier_words("IMO9123456;MMSI 352001234"), vec!["9123456", "imo9123456", "mmsi", "352001234"]);
    }
}
