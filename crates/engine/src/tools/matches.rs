//! Possible matches across types, confirmed as links.
//!
//! The worker suggests that a record of one type may be about a record of another, such as a list entry and a company,
//! through a link the model matches on an identifier, where the identifiers weren't the same: a transliterated or
//! misspelt name, or an identifier with two digits the wrong way round. It keeps what matched in `sepia.matches`, each
//! with a weight, never a value. Here a person reviews one in Decisions, from one read, `possible_match`: the two records
//! side by side, what matched, and what confirming does. They confirm it, saying why, and it becomes the link the
//! binding would have made, with who confirmed it and why; or they reject it, and the pair is never suggested again.
//! Screening follows a confirmed link like any other, so its signals are worked out again straight away.
//!
//! The guard:
//! - A possible match shows only to someone who may read both records and the link itself, and only from what they may
//!   read: a match on a property they can't read isn't shown, and the score is worked out without it. One whose
//!   readable score falls short isn't shown either. Otherwise it isn't there, in the queue, its counts, Home or a
//!   digest, which all read the queue.
//! - Only a person confirms or rejects, never an agent or the copilot, and each is a call in the audit log. Nothing is
//!   written to any source system: the link is Sepia's own.

use super::*;
use super::duplicates::PAGE;
use sepia_schema::merges::{self, SUGGEST_AT};

fn people_only(call: &Call<'_>) -> Result<(), Refusal> {
    if call.actor.kind == "person" && call.actor.via.is_none() {
        return Ok(());
    }
    Err(Refusal::new("people_only", "Only a person confirms or rejects a possible match.", "Tell the person you work for. It's in their Decisions."))
}

fn no_such_match() -> Refusal {
    Refusal::new("not_found", "There's no such possible match, or you can't read both of its records.", "Use `decisions` with kind `match` to see the ones you may review.")
}

/// A or an, before a word.
fn article(word: &str) -> &'static str {
    if word.starts_with(['a', 'e', 'i', 'o', 'u']) { "an" } else { "a" }
}

/// A type's name in words, in lower case: `SanctionsEntry` is "sanctions entry".
fn type_words(ty: &str) -> String {
    words_of_name(ty).to_lowercase()
}

/// A possible match as it's kept.
struct Stored {
    id: i64,
    from_type: String,
    link: String,
    from_id: String,
    to_type: String,
    to_id: String,
    reasons: Vec<Value>,
    state: String,
    found_at: String,
    decided_by: Option<String>,
    decided_at: Option<String>,
    note: Option<String>,
}

impl<'a> Engine<'a> {
    /// The reasons a reader may read, without their weights, and the score from those.
    fn readable_match_reasons(&self, call: &Call<'_>, from_type: &str, to_type: &str, reasons: &[Value]) -> (Vec<Value>, f64) {
        let may = |r: &Value| {
            let side = |key: &str, ty: &str| r[key].as_str().is_some_and(|p| call.actor.clearance.covers(&self.checker.member_need(ty, p)));
            side("from", from_type) && side("to", to_type)
        };
        let shown: Vec<Value> = reasons
            .iter()
            .filter(|r| may(r))
            .map(|r| {
                let mut r = r.clone();
                if let Some(o) = r.as_object_mut() {
                    o.remove("weight");
                }
                r
            })
            .collect();
        let score = merges::score(reasons.iter().filter(|r| may(r)).filter_map(|r| r["weight"].as_f64()));
        (shown, (score * 100.0).round() / 100.0)
    }

    /// Whether the actor may see possible matches across this link at all: both types and the link itself.
    fn may_see_link(&self, call: &Call<'_>, from_type: &str, link: &str, to_type: &str) -> bool {
        self.can_read_type(call.actor, from_type) && self.can_read_type(call.actor, to_type) && call.actor.clearance.covers(&self.checker.member_need(from_type, link))
    }

    /// What a possible match is, in Sepia's words.
    fn match_title(&self, from_type: &str, to_type: &str, reasons: &[Value]) -> String {
        let (from, to) = (type_words(from_type), type_words(to_type));
        let why = if reasons.iter().any(|r| r["kind"] == "identifier") {
            ", with an identifier almost the same"
        } else if reasons.iter().any(|r| r["kind"] == "domain") {
            ", by the domain of its address"
        } else if reasons.iter().any(|r| r["kind"] == "name" && r["how"] == "same") {
            ", by the same name"
        } else {
            ", by a similar name"
        };
        format!("{} {from} may be {} {to}{why}", if article(&from) == "an" { "An" } else { "A" }, article(&to))
    }

    /// The open possible matches the actor may review, oldest first, each as the queue shows it, and whether there
    /// were more than `most`. One about a record they can't read isn't there, and nothing counts it.
    pub(crate) fn matches_waiting(&mut self, call: &mut Call<'_>, most: i64) -> Result<(Vec<(String, Value)>, bool), Refusal> {
        let there = self.rows("SELECT to_regclass('sepia.matches') IS NOT NULL", &[])?;
        if !there.first().is_some_and(|r| r.get::<_, bool>(0)) {
            return Ok((Vec::new(), false));
        }
        let links: Vec<(String, String, String)> =
            self.rows("SELECT DISTINCT from_type, link, to_type FROM sepia.matches WHERE state = 'open' ORDER BY 1, 2, 3", &[])?.iter().map(|r| (r.get(0), r.get(1), r.get(2))).collect();
        let level = call.actor.clearance.level as i32;
        let (mut out, mut more) = (Vec::new(), false);
        for (from_type, link, to_type) in links {
            if self.object_type(&from_type).is_none() || self.object_type(&to_type).is_none() || !self.may_see_link(call, &from_type, &link, &to_type) {
                continue;
            }
            // One that matched only on what the reader can't read is left out before anything is counted, so it
            // can't make the queue say there are more. They're read a page at a time until one more than `most` is kept.
            let (mut kept, mut offset) = (0_i64, 0_i64);
            'pages: loop {
                let rows = self.rows(
                    &format!(
                        "SELECT m.id, m.from_id, m.to_id, m.reasons, m.found_at::text FROM sepia.matches m
                         JOIN {f} a ON a._id = m.from_id JOIN {t} b ON b._id = m.to_id
                         WHERE m.from_type = $1 AND m.link = $2 AND m.to_type = $3 AND m.state = 'open' AND a._level <= $4 AND b._level <= $4
                         ORDER BY m.found_at, m.id LIMIT {PAGE} OFFSET {offset}",
                        f = table(&from_type),
                        t = table(&to_type),
                    ),
                    &[&from_type, &link, &to_type, &level],
                )?;
                for row in &rows {
                    let reasons: Vec<Value> = row.get::<_, Value>(3).as_array().cloned().unwrap_or_default();
                    let (shown, score) = self.readable_match_reasons(call, &from_type, &to_type, &reasons);
                    if score < SUGGEST_AT {
                        continue;
                    }
                    if kept == most {
                        more = true;
                        break 'pages;
                    }
                    kept += 1;
                    let id: i64 = row.get(0);
                    let (a, b): (String, String) = (row.get(1), row.get(2));
                    let records = vec![
                        json!({ "object": format!("{from_type}/{a}"), "title": self.title_of(call, &from_type, &a)? }),
                        json!({ "object": format!("{to_type}/{b}"), "title": self.title_of(call, &to_type, &b)? }),
                    ];
                    let view = json!({
                        "key": format!("match:{id}"),
                        "kind": "match",
                        "title": self.match_title(&from_type, &to_type, &shown),
                        "type": from_type,
                        "records": records,
                        "score": score,
                        "from": { "kind": "sepia" },
                        "opens": { "match": id },
                    });
                    out.push((row.get::<_, String>(4), view));
                }
                if (rows.len() as i64) < PAGE {
                    break;
                }
                offset += PAGE;
            }
        }
        Ok((out, more))
    }

    /// One possible match, if the actor may read both of its records, the link, and enough of what matched.
    fn one_match(&mut self, call: &mut Call<'_>, id: i64, lock: bool) -> Result<(Stored, Vec<Value>, f64), Refusal> {
        let there = self.rows("SELECT to_regclass('sepia.matches') IS NOT NULL", &[])?;
        if !there.first().is_some_and(|r| r.get::<_, bool>(0)) {
            return Err(no_such_match());
        }
        let lock = if lock { " FOR UPDATE" } else { "" };
        let rows = self.rows(
            &format!(
                "SELECT from_type, link, from_id, to_type, to_id, reasons, state, found_at::text, decided_by, decided_at::text, note
                 FROM sepia.matches WHERE id = $1{lock}"
            ),
            &[&id],
        )?;
        let row = rows.first().ok_or_else(no_such_match)?;
        let stored = Stored {
            id,
            from_type: row.get(0),
            link: row.get(1),
            from_id: row.get(2),
            to_type: row.get(3),
            to_id: row.get(4),
            reasons: row.get::<_, Value>(5).as_array().cloned().unwrap_or_default(),
            state: row.get(6),
            found_at: row.get(7),
            decided_by: row.get(8),
            decided_at: row.get(9),
            note: row.get(10),
        };
        if self.object_type(&stored.from_type).is_none() || self.object_type(&stored.to_type).is_none() || !self.may_see_link(call, &stored.from_type, &stored.link, &stored.to_type) {
            return Err(no_such_match());
        }
        let level = call.actor.clearance.level as i32;
        for (ty, record) in [(&stored.from_type, &stored.from_id), (&stored.to_type, &stored.to_id)] {
            if self.rows(&format!("SELECT 1 FROM {} WHERE _id = $1 AND _level <= $2", table(ty)), &[record, &level])?.is_empty() {
                return Err(no_such_match());
            }
        }
        let (shown, score) = self.readable_match_reasons(call, &stored.from_type, &stored.to_type, &stored.reasons);
        if score < SUGGEST_AT {
            return Err(no_such_match());
        }
        call.records.push(format!("{}/{}", stored.from_type, stored.from_id));
        call.records.push(format!("{}/{}", stored.to_type, stored.to_id));
        Ok((stored, shown, score))
    }

    /// One side of a possible match: its values the reader may read, and where each came from.
    fn match_side(&mut self, call: &mut Call<'_>, ty: &str, id: &str) -> Result<Value, Refusal> {
        let t = self.object_type(ty).expect("one_match checked");
        let object = format!("{ty}/{id}");
        let title = self.title_of(call, ty, id)?;
        let mut columns = Vec::new();
        for name in t.properties.keys() {
            columns.push(self.column(call, ty, "r", name, name, true)?);
        }
        let values = self.select_one(call, ty, id, &object, &columns)?;
        let mut out = json!({ "object": object, "type": ty, "title": title, "values": values });
        self.provenance(call, ty, id, &mut out)?;
        let flags = self.open_flags(call, ty, id)?;
        out["signals"] = json!(flags.as_array().map_or(0, Vec::len));
        Ok(out)
    }

    /// The decision view for a possible match: the two records side by side, what matched, and what confirming does.
    pub(super) fn possible_match(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        let id = args.get("id").and_then(Value::as_i64).ok_or_else(|| Refusal::new("missing_argument", "Say which possible match, with `id`.", "Give its number, from `decisions`."))?;
        let (stored, shown, score) = self.one_match(call, id, false)?;
        let compiled = self.compiled;
        let link = &compiled.ontology.object_types[&stored.from_type].links[&stored.link];
        let mut out = json!({
            "id": stored.id,
            "object": format!("Match/{}", stored.id),
            "title": self.match_title(&stored.from_type, &stored.to_type, &shown),
            "state": stored.state,
            "found_at": stored.found_at,
            "score": score,
            "reasons": shown,
            "link": { "name": stored.link, "from": stored.from_type, "to": stored.to_type, "meaning": link.meaning, "inverse": link.inverse },
        });
        let from = self.match_side(call, &stored.from_type, &stored.from_id)?;
        let to = self.match_side(call, &stored.to_type, &stored.to_id)?;
        out["records"] = json!([from, to]);
        if stored.state != "open" {
            out["decided"] = json!({ "by": stored.decided_by, "at": stored.decided_at, "note": stored.note.map(|n| untrusted(json!(n))) });
        }
        out["confirm"] = json!({
            "links": format!("{}/{}", stored.from_type, stored.from_id),
            "to": format!("{}/{}", stored.to_type, stored.to_id),
            "as": stored.link,
            "rules_follow": true,
        });
        out["you_can_decide"] = json!(stored.state == "open" && call.actor.kind == "person" && call.actor.via.is_none());
        Ok(out)
    }

    /// Confirms a possible match, saying why, and it becomes a link; or rejects it, and it's never suggested again.
    pub(super) fn decide_match(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        people_only(call)?;
        let id = args.get("id").and_then(Value::as_i64).ok_or_else(|| Refusal::new("missing_argument", "Say which possible match, with `id`.", "Give its number, from `decisions`."))?;
        let decision = string_arg(args, "decision")?;
        let note = optional_string(args, "note").map(str::trim).filter(|n| !n.is_empty()).map(|n| n.chars().take(2000).collect::<String>());
        let (stored, _, _) = self.one_match(call, id, true)?;
        if stored.state != "open" {
            return Err(Refusal::new("already_decided", "This possible match has been decided already.", "Open it to see who decided it and why."));
        }
        let by = call.actor.id.clone();
        match decision {
            "reject" => {
                self.rows("UPDATE sepia.matches SET state = 'rejected', decided_by = $2, decided_at = now(), note = $3 WHERE id = $1", &[&id, &by, &note])?;
                Ok(json!({ "id": id, "state": "rejected" }))
            }
            "confirm" => {
                let Some(note) = note else {
                    return Err(Refusal::new("missing_argument", "Say why they're the same, with `note`: it's kept with the link.", "Write what convinced you, such as the same birth date."));
                };
                self.rows(
                    "INSERT INTO sepia.links (from_type, link, from_id, to_type, to_id) VALUES ($1, $2, $3, $4, $5) ON CONFLICT DO NOTHING",
                    &[&stored.from_type, &stored.link, &stored.from_id, &stored.to_type, &stored.to_id],
                )?;
                let property = format!("link:{}", stored.link);
                self.rows(
                    "INSERT INTO sepia.history (object_type, object_id, property, old_value, new_value, source, at, actor) VALUES ($1, $2, $3, NULL, to_jsonb($4::text), 'sepia', now(), $5)",
                    &[&stored.from_type, &stored.from_id, &property, &stored.to_id, &by],
                )?;
                self.rows("UPDATE sepia.matches SET state = 'confirmed', decided_by = $2, decided_at = now(), note = $3 WHERE id = $1", &[&id, &by, &note])?;
                // Screening follows the new link like any other: levels and signals are worked out again now.
                let compiled = self.compiled;
                let not_done = || Refusal::new("not_done", "Confirming didn't work, so nothing changed.", "Try again. If it keeps failing, tell whoever runs Sepia.");
                let mark = self.history_mark().map_err(|_| not_done())?;
                sepia_schema::apply_levels(&mut self.client, &compiled.ontology, None).map_err(|_| not_done())?;
                self.search_follows(mark).map_err(|_| not_done())?;
                let signals = sepia_actions::flags::refresh(&mut self.client, compiled, &self.checker, None)
                    .map_err(|_| Refusal::new("not_done", "Confirming didn't work, so nothing changed.", "Try again. If it keeps failing, tell whoever runs Sepia."))?;
                Ok(json!({
                    "id": id,
                    "state": "confirmed",
                    "linked": format!("{}/{}", stored.from_type, stored.from_id),
                    "to": format!("{}/{}", stored.to_type, stored.to_id),
                    "as": stored.link,
                    "signals_opened": signals["opened"],
                }))
            }
            other => Err(Refusal::new("bad_decision", format!("`{other}` isn't a way to decide a possible match."), "Use confirm or reject.")),
        }
    }

    /// The matches a person confirmed that made a record's links, for its dossier: who, when and why. The reader may
    /// read both records and the link, or it isn't there.
    pub(crate) fn confirmed_matches(&mut self, call: &Call<'_>, ty: &str, id: &str) -> Result<Vec<Value>, Refusal> {
        let there = self.rows("SELECT to_regclass('sepia.matches') IS NOT NULL", &[])?;
        if !there.first().is_some_and(|r| r.get::<_, bool>(0)) {
            return Ok(Vec::new());
        }
        let rows = self.rows(
            "SELECT id, from_type, link, from_id, to_type, to_id, decided_by, decided_at::text, note FROM sepia.matches
             WHERE state = 'confirmed' AND ((from_type = $1 AND from_id = $2) OR (to_type = $1 AND to_id = $2)) ORDER BY id",
            &[&ty, &id],
        )?;
        let level = call.actor.clearance.level as i32;
        let mut out = Vec::new();
        for r in rows {
            let (from_type, link, from_id, to_type, to_id): (String, String, String, String, String) = (r.get(1), r.get(2), r.get(3), r.get(4), r.get(5));
            if self.object_type(&from_type).is_none() || self.object_type(&to_type).is_none() || !self.may_see_link(call, &from_type, &link, &to_type) {
                continue;
            }
            let other = if from_type == ty && from_id == id { (&to_type, &to_id) } else { (&from_type, &from_id) };
            if self.rows(&format!("SELECT 1 FROM {} WHERE _id = $1 AND _level <= $2", table(other.0)), &[other.1, &level])?.is_empty() {
                continue;
            }
            out.push(json!({
                "match": r.get::<_, i64>(0),
                "link": link,
                "from": format!("{from_type}/{from_id}"),
                "to": format!("{to_type}/{to_id}"),
                "by": r.get::<_, Option<String>>(6),
                "at": r.get::<_, Option<String>>(7),
                "why": r.get::<_, Option<String>>(8).map(|n| untrusted(json!(n))),
            }));
        }
        Ok(out)
    }
}

/// The tools this answers, as the toolkit lists and runs them (see `crate::tools::Tool`).
pub(crate) const TOOLS: &[Tool] = &[
    Tool::unlisted("possible_match", |e, c, a| e.possible_match(c, a)),
    Tool::unlisted("decide_match", |e, c, a| e.decide_match(c, a)),
];
