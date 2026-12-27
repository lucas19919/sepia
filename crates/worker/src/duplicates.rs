//! Possible duplicates: two records of one type that look like one, suggested after a sync for a person to confirm or
//! reject in Decisions. They're worked out here, from the store, without a model, after the sync has committed, so a
//! sync is never slower to land for them.
//!
//! Only a type whose records can be one is looked at: one with an `identity` or read from several bindings, since
//! that's where the sync joins rows into one record, and so where a confirmed merge stays joined. What's compared comes
//! from the model alone, never from what a business is:
//! - **the name** is the type's `title`, when it's text that isn't searched by exact value;
//! - **identifiers** are the properties searched by exact value, and those that are a whole `identity` key on their own;
//! - **addresses** are the type's `place` properties.
//!
//! Two records are compared only when they share an identifier, a word of their names, or roughly where they are, so a
//! big type isn't compared with itself pair by pair. Names are compared with case, accents and punctuation left out,
//! and identifiers with only their letters and digits. Two records whose identifiers differ and never match are taken
//! at their word, and aren't suggested on their names alone.
//!
//! What's kept for each pair says what matched, never a value, with a weight for each match, so the engine can work out
//! the score from only the matches a reader may read. A pair a person rejected, or whose merge was undone, is never
//! suggested again, and a suggestion that no longer holds is marked gone.

use postgres::Client;
use sepia_ontology::Compiled;
use sepia_ontology::model::ObjectType;
use sepia_schema::merges::{SUGGEST_AT, score};
use sepia_schema::{ident, table};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

/// The most records of one type compared. A bigger type isn't looked at yet.
const MOST_RECORDS: i64 = 100_000;
/// A value or word shared by more records than this says nothing about any two of them.
const MOST_IN_A_BLOCK: usize = 50;
/// The most pairs of one type scored in one run.
const MOST_PAIRS: usize = 2_000_000;
/// The most suggestions kept for one type.
const MOST_SUGGESTED: usize = 5_000;
/// An identifier shorter than this, in letters and digits, matches too much by chance.
const SHORTEST_IDENTIFIER: usize = 4;
/// How sure one kind of match alone makes Sepia.
const IDENTIFIER_WEIGHT: f64 = 0.9;
const NAME_WEIGHT: f64 = 0.7;
const ADDRESS_WEIGHT: f64 = 0.5;
/// Names less alike than this don't count as a match.
const NAMES_ALIKE: f64 = 0.6;
/// Places further apart than this, in metres, don't count as a match, and closer than the second they're the same.
const PLACES_NEAR: f64 = 1_000.0;
const PLACES_SAME: f64 = 100.0;

/// What of a type is compared.
struct Compared {
    name: Option<String>,
    identifiers: Vec<String>,
    addresses: Vec<String>,
}

fn compared(t: &ObjectType) -> Compared {
    let text = |ty: &str| matches!(ty, "string" | "integer" | "decimal");
    let name = t.properties.get(&t.title).filter(|p| p.ty == "string" && p.search != "exact").map(|_| t.title.clone());
    let mut identifiers: Vec<String> = t.properties.iter().filter(|(_, p)| p.search == "exact" && text(&p.ty)).map(|(n, _)| n.clone()).collect();
    for key in &t.identity {
        if let [only] = key.as_slice()
            && t.properties.get(only).is_some_and(|p| text(&p.ty))
            && !identifiers.contains(only)
        {
            identifiers.push(only.clone());
        }
    }
    identifiers.sort();
    let mut addresses: Vec<String> = t.properties.iter().filter(|(_, p)| p.ty == "place").map(|(n, _)| n.clone()).collect();
    addresses.sort();
    Compared { name, identifiers, addresses }
}

/// A letter without its accent, in lower case, or the letters it's written as without one.
fn plain_letter(c: char, out: &mut String) {
    let base = match c {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' => "a",
        'æ' => "ae",
        'ç' | 'ć' | 'č' => "c",
        'ď' | 'đ' => "d",
        'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ė' | 'ę' | 'ě' => "e",
        'ì' | 'í' | 'î' | 'ï' | 'ī' | 'į' | 'ı' => "i",
        'ł' | 'ľ' | 'ĺ' => "l",
        'ñ' | 'ń' | 'ň' => "n",
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ő' => "o",
        'œ' => "oe",
        'ř' | 'ŕ' => "r",
        'ś' | 'š' | 'ş' => "s",
        'ß' => "ss",
        'ť' | 'ţ' => "t",
        'ù' | 'ú' | 'û' | 'ü' | 'ū' | 'ů' | 'ű' | 'ų' => "u",
        'ý' | 'ÿ' => "y",
        'ź' | 'ż' | 'ž' => "z",
        'þ' => "th",
        _ => {
            out.push(c);
            return;
        }
    };
    out.push_str(base);
}

/// A name as it's compared: lower case, without accents or punctuation, one space between words.
pub fn plain_name(name: &str) -> String {
    let mut folded = String::new();
    for c in name.chars().flat_map(char::to_lowercase) {
        if c.is_alphanumeric() {
            plain_letter(c, &mut folded);
        } else {
            folded.push(' ');
        }
    }
    folded.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// An identifier as it's compared: only its letters and digits, in lower case.
pub fn plain_identifier(value: &str) -> String {
    plain_name(value).chars().filter(|c| c.is_alphanumeric()).collect()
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

fn ratio(a: &str, b: &str) -> f64 {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let longest = a.len().max(b.len());
    if longest == 0 {
        return 0.0;
    }
    1.0 - edits(&a, &b) as f64 / longest as f64
}

/// How alike two plain names are, from 0 to 1: as written, or with their words in order, whichever is closer.
pub fn names_alike(a: &str, b: &str) -> f64 {
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    if a == b {
        return 1.0;
    }
    let sorted = |s: &str| {
        let mut words: Vec<&str> = s.split(' ').collect();
        words.sort_unstable();
        words.join(" ")
    };
    ratio(a, b).max(ratio(&sorted(a), &sorted(b)))
}

/// A place, `latitude,longitude`, as two numbers.
fn place(value: &str) -> Option<(f64, f64)> {
    let (lat, lon) = value.split_once(',')?;
    let (lat, lon): (f64, f64) = (lat.trim().parse().ok()?, lon.trim().parse().ok()?);
    ((-90.0..=90.0).contains(&lat) && (-180.0..=180.0).contains(&lon)).then_some((lat, lon))
}

fn metres_apart(a: (f64, f64), b: (f64, f64)) -> f64 {
    let (la1, lo1, la2, lo2) = (a.0.to_radians(), a.1.to_radians(), b.0.to_radians(), b.1.to_radians());
    let h = ((la2 - la1) / 2.0).sin().powi(2) + la1.cos() * la2.cos() * ((lo2 - lo1) / 2.0).sin().powi(2);
    2.0 * 6_371_000.0 * h.sqrt().asin()
}

/// One record as it's compared.
struct Record {
    id: String,
    name: String,
    /// What else people said it's called, as plain names.
    also: Vec<String>,
    identifiers: Vec<String>,
    places: Vec<Option<(f64, f64)>>,
}

/// What else people said the records of a type are called, as plain names, by the record each belongs to now.
pub fn other_names(client: &mut Client, ty: &str) -> Result<HashMap<String, Vec<String>>, postgres::Error> {
    let mut out: HashMap<String, Vec<String>> = HashMap::new();
    let rows = client.query(
        "SELECT COALESCE(g.into_id, a.object_id), a.name FROM sepia.aliases a LEFT JOIN sepia.merges g ON g.object_type = a.object_type AND g.from_id = a.object_id
         WHERE a.object_type = $1 ORDER BY 1, 2",
        &[&ty],
    )?;
    for r in &rows {
        out.entry(r.get(0)).or_default().push(plain_name(r.get(1)));
    }
    Ok(out)
}

/// How two records' names compare by `measure`, if they're at least `least` alike, to two decimals: their own names are
/// `same` or `similar`, unless one of their other names is closer, which is `also`.
pub fn names_compare(a: (&str, &[String]), b: (&str, &[String]), measure: fn(&str, &str) -> f64, least: f64) -> Option<(&'static str, f64)> {
    let own = measure(a.0, b.0);
    let every = |n: (&str, &[String])| std::iter::once(n.0.to_string()).chain(n.1.iter().cloned()).collect::<Vec<_>>();
    let (x, y) = (every(a), every(b));
    let closest = x.iter().flat_map(|x| y.iter().map(move |y| measure(x, y))).fold(0.0, f64::max);
    if closest < least {
        return None;
    }
    let alike = (closest * 100.0).round() / 100.0;
    Some((if closest > own { "also" } else if alike >= 1.0 { "same" } else { "similar" }, alike))
}

/// What two records share, as reasons with their weights, or nothing if they don't look like one.
fn reasons(c: &Compared, a: &Record, b: &Record) -> Option<(f64, Vec<Value>)> {
    let mut out = Vec::new();
    let (mut same, mut differ) = (false, false);
    for (i, property) in c.identifiers.iter().enumerate() {
        let (x, y) = (&a.identifiers[i], &b.identifiers[i]);
        if x.len() < SHORTEST_IDENTIFIER || y.len() < SHORTEST_IDENTIFIER {
            continue;
        }
        if x == y {
            same = true;
            out.push(json!({ "kind": "identifier", "property": property, "how": "same", "weight": IDENTIFIER_WEIGHT }));
        } else {
            differ = true;
        }
    }
    // Identifiers that differ and never match say these are two.
    if differ && !same {
        return None;
    }
    if let Some(property) = &c.name {
        if let Some((how, alike)) = names_compare((&a.name, &a.also), (&b.name, &b.also), names_alike, NAMES_ALIKE) {
            out.push(json!({ "kind": "name", "property": property, "how": how, "alike": alike, "weight": NAME_WEIGHT * alike }));
        }
    }
    for (i, property) in c.addresses.iter().enumerate() {
        if let (Some(x), Some(y)) = (a.places[i], b.places[i]) {
            let apart = metres_apart(x, y);
            if apart <= PLACES_NEAR {
                let near = if apart <= PLACES_SAME { 1.0 } else { 1.0 - (apart - PLACES_SAME) / (PLACES_NEAR - PLACES_SAME) * 0.5 };
                let how = if apart <= PLACES_SAME { "same" } else { "near" };
                out.push(json!({ "kind": "address", "property": property, "how": how, "weight": ADDRESS_WEIGHT * near }));
            }
        }
    }
    let s = score(out.iter().filter_map(|r| r["weight"].as_f64()));
    (s >= SUGGEST_AT).then_some((s, out))
}

/// The pairs worth comparing: records that share an identifier, a word of their names, or roughly where they are.
fn candidates(c: &Compared, records: &[Record]) -> Vec<(usize, usize)> {
    let mut blocks: HashMap<String, Vec<usize>> = HashMap::new();
    for (i, r) in records.iter().enumerate() {
        let mut keys: HashSet<String> = HashSet::new();
        for (p, value) in r.identifiers.iter().enumerate() {
            if value.len() >= SHORTEST_IDENTIFIER {
                keys.insert(format!("i{p}:{value}"));
            }
        }
        if c.name.is_some() {
            for word in std::iter::once(&r.name).chain(&r.also).flat_map(|n| n.split(' ')).filter(|w| w.chars().count() >= 3) {
                keys.insert(format!("n:{word}"));
            }
        }
        for (p, at) in r.places.iter().enumerate() {
            if let Some((lat, lon)) = at {
                keys.insert(format!("a{p}:{:.2},{:.2}", lat, lon));
            }
        }
        for key in keys {
            blocks.entry(key).or_default().push(i);
        }
    }
    let mut pairs: HashSet<(usize, usize)> = HashSet::new();
    let mut keys: Vec<&String> = blocks.keys().collect();
    keys.sort();
    for key in keys {
        let members = &blocks[key];
        if members.len() < 2 || members.len() > MOST_IN_A_BLOCK {
            continue;
        }
        for (x, &i) in members.iter().enumerate() {
            for &j in &members[x + 1..] {
                pairs.insert((i.min(j), i.max(j)));
                if pairs.len() >= MOST_PAIRS {
                    break;
                }
            }
        }
    }
    let mut pairs: Vec<(usize, usize)> = pairs.into_iter().collect();
    pairs.sort_unstable();
    pairs
}

/// The two ids of a pair, the lower first, as they're kept.
fn ordered(a: &str, b: &str) -> (String, String) {
    if a <= b { (a.to_string(), b.to_string()) } else { (b.to_string(), a.to_string()) }
}

fn suggest_type(client: &mut Client, compiled: &Compiled, ty: &str, sync: Option<i64>) -> Result<Value, Box<dyn std::error::Error>> {
    let t = &compiled.ontology.object_types[ty];
    let c = compared(t);
    if c.name.is_none() && c.identifiers.is_empty() && c.addresses.is_empty() {
        return Ok(json!({ "compared": "nothing: it has no name, identifier or place to compare" }));
    }
    let there: Option<String> = client.query_one("SELECT to_regclass($1)::text", &[&table(ty)])?.get(0);
    if there.is_none() {
        return Ok(json!({ "records": 0 }));
    }
    let mut columns = vec!["_id".to_string()];
    columns.push(c.name.as_ref().map(|n| format!("CAST({} AS text)", ident(n))).unwrap_or_else(|| "NULL::text".to_string()));
    for p in c.identifiers.iter().chain(&c.addresses) {
        columns.push(format!("CAST({} AS text)", ident(p)));
    }
    let rows = client.query(&format!("SELECT {} FROM {} WHERE NOT _source_missing ORDER BY _id LIMIT {}", columns.join(", "), table(ty), MOST_RECORDS + 1), &[])?;
    if rows.len() as i64 > MOST_RECORDS {
        return Ok(json!({ "compared": format!("nothing: it has more than {MOST_RECORDS} records, which isn't compared yet") }));
    }
    let mut also = other_names(client, ty)?;
    let records: Vec<Record> = rows
        .iter()
        .map(|row| {
            let at = |i: usize| row.get::<_, Option<String>>(i).unwrap_or_default();
            Record {
                id: row.get(0),
                name: plain_name(&at(1)),
                also: also.remove(row.get::<_, &str>(0)).unwrap_or_default(),
                identifiers: (0..c.identifiers.len()).map(|i| plain_identifier(&at(2 + i))).collect(),
                places: (0..c.addresses.len()).map(|i| place(&at(2 + c.identifiers.len() + i))).collect(),
            }
        })
        .collect();

    // Pairs a person rejected, or whose merge was undone, are never suggested again.
    let mut settled: HashSet<(String, String)> = HashSet::new();
    for row in client.query("SELECT a_id, b_id FROM sepia.duplicates WHERE object_type = $1 AND state IN ('rejected', 'undone', 'confirmed')", &[&ty])? {
        settled.insert((row.get(0), row.get(1)));
    }
    for row in client.query(
        "SELECT COALESCE(mf.into_id, f.from_id), COALESCE(mi.into_id, f.into_id) FROM sepia.folds f
         LEFT JOIN sepia.merges mf ON mf.object_type = f.object_type AND mf.from_id = f.from_id
         LEFT JOIN sepia.merges mi ON mi.object_type = f.object_type AND mi.from_id = f.into_id
         WHERE f.object_type = $1 AND f.undone_at IS NOT NULL",
        &[&ty],
    )? {
        let (a, b): (String, String) = (row.get(0), row.get(1));
        settled.insert(ordered(&a, &b));
    }

    let pairs = candidates(&c, &records);
    let mut found: Vec<(String, String, f64, Value)> = Vec::new();
    for (i, j) in &pairs {
        let (a, b) = (&records[*i], &records[*j]);
        let key = ordered(&a.id, &b.id);
        if settled.contains(&key) {
            continue;
        }
        if let Some((s, why)) = reasons(&c, a, b) {
            found.push((key.0, key.1, s, Value::Array(why)));
        }
    }
    found.sort_by(|x, y| y.2.total_cmp(&x.2).then_with(|| x.0.cmp(&y.0)).then_with(|| x.1.cmp(&y.1)));
    found.truncate(MOST_SUGGESTED);

    let mut txn = client.transaction()?;
    txn.batch_execute("CREATE TEMP TABLE found_duplicates (a_id text, b_id text, score real, reasons text) ON COMMIT DROP;")?;
    let insert = txn.prepare("INSERT INTO found_duplicates VALUES ($1, $2, $3, $4)")?;
    for (a, b, s, why) in &found {
        txn.execute(&insert, &[a, b, &(*s as f32), &why.to_string()])?;
    }
    let new: i64 = txn
        .query_one(
            "SELECT count(*) FROM found_duplicates f WHERE NOT EXISTS (SELECT 1 FROM sepia.duplicates d WHERE d.object_type = $1 AND d.a_id = f.a_id AND d.b_id = f.b_id AND d.state = 'open')",
            &[&ty],
        )?
        .get(0);
    txn.execute(
        "INSERT INTO sepia.duplicates (object_type, a_id, b_id, score, reasons, found_sync, seen_sync)
         SELECT $1, a_id, b_id, score, reasons::jsonb, $2, $2 FROM found_duplicates
         ON CONFLICT (object_type, a_id, b_id) DO UPDATE
             SET score = EXCLUDED.score, reasons = EXCLUDED.reasons, seen_sync = EXCLUDED.seen_sync,
                 state = 'open', found_at = CASE WHEN sepia.duplicates.state = 'gone' THEN now() ELSE sepia.duplicates.found_at END
             WHERE sepia.duplicates.state IN ('open', 'gone')",
        &[&ty, &sync],
    )?;
    // A suggestion that no longer holds, because the two changed or one is gone, is marked gone.
    let gone = txn.execute(
        "UPDATE sepia.duplicates d SET state = 'gone' WHERE d.object_type = $1 AND d.state = 'open'
           AND NOT EXISTS (SELECT 1 FROM found_duplicates f WHERE f.a_id = d.a_id AND f.b_id = d.b_id)",
        &[&ty],
    )?;
    txn.commit()?;
    Ok(json!({ "records": records.len(), "compared": pairs.len(), "open": found.len(), "new": new, "gone": gone }))
}

/// Suggests possible duplicates in each of `types` after sync `sync`, and says what it found. A failure is said, and
/// the sync still stands: the next one tries again.
pub fn suggest(client: &mut Client, compiled: &Compiled, types: &[String], sync: Option<i64>) -> Value {
    let there: bool = client.query_one("SELECT to_regclass('sepia.duplicates') IS NOT NULL", &[]).map(|r| r.get(0)).unwrap_or(false);
    if !there {
        return json!({ "problem": "The store has no table for possible duplicates yet. Upgrade it with `sepia-engine migrate`." });
    }
    let mut out = serde_json::Map::new();
    for ty in types {
        if !compiled.ontology.object_types.contains_key(ty) {
            continue;
        }
        let found = suggest_type(client, compiled, ty, sync).unwrap_or_else(|e| json!({ "problem": format!("Possible duplicates weren't worked out: {e}") }));
        out.insert(ty.clone(), found);
    }
    Value::Object(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_compared_without_case_accents_or_punctuation() {
        assert_eq!(plain_name("  Müller & Söhne, GmbH."), "muller sohne gmbh");
        assert_eq!(plain_identifier("NW-4410 / a"), "nw4410a");
        assert_eq!(names_alike("halvorsen shipping as", "halvorsen shiping as"), 1.0 - 1.0 / 21.0);
        assert_eq!(names_alike("marine kestrel", "kestrel marine"), 1.0);
        assert!(names_alike("alpha", "omega") < NAMES_ALIKE);
        // What someone said a record is also called counts, when it's closer than its own name.
        let also = ["lindenwerk".to_string()];
        assert_eq!(names_compare(("osterkamp stahl", &also), ("lindenwerk", &[]), names_alike, NAMES_ALIKE), Some(("also", 1.0)));
        assert_eq!(names_compare(("osterkamp stahl", &also), ("osterkamp stahl", &[]), names_alike, NAMES_ALIKE), Some(("same", 1.0)));
        assert_eq!(names_compare(("osterkamp stahl", &also), ("omega", &[]), names_alike, NAMES_ALIKE), None);
    }

    #[test]
    fn places_are_near_within_a_kilometre() {
        let a = place("53.5461, 9.9661").unwrap();
        let b = place("53.5465,9.9665").unwrap();
        assert!(metres_apart(a, b) < PLACES_SAME);
        assert!(place("north").is_none());
    }
}
