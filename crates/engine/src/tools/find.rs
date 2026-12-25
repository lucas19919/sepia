//! Search from anywhere: what Ctrl+K finds, by title, key or the words in it, at the searcher's clearance. Each kind of
//! thing it finds is a source, and the search only asks each source in turn, so a new kind, such as investigations, is
//! one more source in `SOURCES` and nothing else here changes. A source only ever returns what the searcher may read,
//! or for an action, may run, and never says how many it left out.

use super::*;
use crate::dashboards;
use passages::{Looking, Shelf};
use std::collections::BTreeSet;

/// The most each source gives back. The palette shows a few of each, and the full search is one step away in Explore.
const MOST_EACH: usize = 8;
/// What's typed has to be this long to search, since one letter matches nearly everything. A number, such as a
/// board's, can be shorter, and so can a script that writes a whole word in one character, such as a Chinese surname.
const SHORTEST: usize = 2;
const LONGEST: usize = 200;

/// One kind of thing search finds, and how to find it. It runs inside the search's one call, so its reads are in the
/// same snapshot under the same guard, and on the record as that call.
struct Source {
    kind: &'static str,
    find: for<'a, 'c> fn(&mut Engine<'a>, &mut Call<'c>, &str) -> Result<Vec<Value>, Refusal>,
}

const SOURCES: [Source; 5] = [
    Source { kind: "record", find: records },
    Source { kind: "document", find: documents },
    Source { kind: "email", find: email },
    Source { kind: "board", find: boards },
    Source { kind: "action", find: actions },
];

impl<'a> Engine<'a> {
    pub(crate) fn find(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        let text = string_arg(args, "text")?.trim().to_string();
        let length = text.chars().count();
        if length > LONGEST {
            return Err(Refusal::new("too_long", format!("Search for at most {LONGEST} characters."), "Type less."));
        }
        let mut groups = Vec::new();
        let mut listed = BTreeSet::new();
        if length >= SHORTEST || (length > 0 && text.chars().all(|c| c.is_ascii_digit() || is_a_word(c))) {
            for source in &SOURCES {
                let mut found = (source.find)(self, call, &text)?;
                // A thread found by its subject is a record already.
                found.retain(|f| f["object"].as_str().is_none_or(|object| listed.insert(object.to_string())));
                if !found.is_empty() {
                    groups.push(json!({ "kind": source.kind, "found": found }));
                }
            }
        }
        Ok(json!({ "groups": groups }))
    }
}

/// Whether a character can be a whole word: Chinese, Japanese and Korean ones.
fn is_a_word(c: char) -> bool {
    matches!(c, '\u{3040}'..='\u{30FF}' | '\u{3400}'..='\u{9FFF}' | '\u{AC00}'..='\u{D7A3}' | '\u{F900}'..='\u{FAFF}' | '\u{20000}'..='\u{3FFFF}')
}

/// Whether what's typed is in a name, ignoring case and how the name's words are joined.
fn named(name: &str, text: &str) -> bool {
    let text = text.to_lowercase();
    name.to_lowercase().contains(&text) || words_of_name(name).to_lowercase().contains(&text)
}

/// Records, by an exact key or the words in their titles, the way `search` finds them without asking a model what
/// they mean.
fn records(engine: &mut Engine<'_>, call: &mut Call<'_>, text: &str) -> Result<Vec<Value>, Refusal> {
    let found = engine.search_records(call, text, None, false)?;
    Ok(found["results"].as_array().into_iter().flatten().take(MOST_EACH).map(|r| json!({ "object": r["object"], "title": r["title"] })).collect())
}

/// Documents, by their names or the words in them, each at its best passage.
fn documents(engine: &mut Engine<'_>, call: &mut Call<'_>, text: &str) -> Result<Vec<Value>, Refusal> {
    let passages = said_in(engine, call, text, Shelf::Documents, "document_id")?;
    let given = ["document_id", "title", "filename", "source", "page", "page_count"];
    Ok(passages.iter().map(|p| given.iter().map(|key| (key.to_string(), p[*key].clone())).collect::<Map<String, Value>>().into()).collect())
}

/// Email threads, by the words in their messages.
fn email(engine: &mut Engine<'_>, call: &mut Call<'_>, text: &str) -> Result<Vec<Value>, Refusal> {
    let passages = said_in(engine, call, text, Shelf::Messages, "object")?;
    Ok(passages.iter().map(|p| json!({ "object": p["object"], "title": p["title"], "at": p["at"] })).collect())
}

/// The best passage of each document or thread that has the words, best first.
fn said_in(engine: &mut Engine<'_>, call: &mut Call<'_>, text: &str, shelf: Shelf, each: &str) -> Result<Vec<Value>, Refusal> {
    let looking = Looking { query: text, shelves: &[shelf], object: None, document: None, thoroughly: false, limit: MOST_EACH * 3 };
    let (mut passages, _) = engine.find_passages(call, &looking)?;
    let mut seen = BTreeSet::new();
    passages.retain(|p| p[each].as_str().is_some_and(|of| seen.insert(of.to_string())));
    passages.truncate(MOST_EACH);
    Ok(passages)
}

/// The person's boards and the ones shared with them, by the title they're shown, which for a board written above
/// them isn't its written title. A board's key is its number.
fn boards(engine: &mut Engine<'_>, call: &mut Call<'_>, text: &str) -> Result<Vec<Value>, Refusal> {
    let actor = call.actor;
    if actor.kind != "person" {
        return Ok(Vec::new());
    }
    let rows = engine.rows(
        &format!(
            "SELECT d.id, d.title, d.is_home, d.owner, d.writer_level, d.writer_compartments
             FROM sepia.dashboards d
             WHERE d.owner = $1 OR {}
             ORDER BY d.owner <> $1, d.is_home DESC, d.id",
            dashboards::shared_with(1)
        ),
        &[&actor.id],
    )?;
    let levels = engine.compiled.ontology.levels.clone();
    let mut found = Vec::new();
    for row in rows {
        let id: i64 = row.get(0);
        let owner: String = row.get(3);
        let mine = owner == actor.id;
        let (level, compartments) = dashboards::stamp(&mut engine.client, &levels, &owner, row.get(4), row.get(5));
        let title = dashboards::board_title(actor, &owner, level, &compartments, row.get::<_, String>(1));
        if !named(&title, text) && text != id.to_string() {
            continue;
        }
        found.push(json!({ "board": id, "title": title, "home": row.get::<_, bool>(2) && mine, "mine": mine }));
        if found.len() >= MOST_EACH {
            break;
        }
    }
    Ok(found)
}

/// The actions the searcher may run, by their name, on types they may read.
fn actions(engine: &mut Engine<'_>, call: &mut Call<'_>, text: &str) -> Result<Vec<Value>, Refusal> {
    let compiled = engine.compiled;
    let mut found = Vec::new();
    for (ty, t) in &compiled.ontology.object_types {
        if !engine.can_read_type(call.actor, ty) {
            continue;
        }
        for (name, action) in &t.actions {
            if !call.actor.clearance.covers(&engine.run_need(ty, name)) || !named(name, text) {
                continue;
            }
            found.push(json!({ "type": ty, "action": name, "meaning": action.meaning, "target": action.target, "eyes": engine.eyes_for(call, ty, name) }));
            if found.len() >= MOST_EACH {
                return Ok(found);
            }
        }
    }
    Ok(found)
}

/// The tools this answers, as the toolkit lists and runs them (see `crate::tools::Tool`).
pub(crate) const TOOLS: &[Tool] = &[
    Tool::unlisted("find", |e, c, a| e.find(c, a)),
];
