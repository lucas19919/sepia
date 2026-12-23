//! Possible duplicates in Decisions, and undoing a merge (Decisions).
//!
//! The worker suggests two records of one type that look like one, after a sync and without a model, and keeps what
//! matched in `sepia.duplicates`: a name, an identifier or a place, as the model declares them, each with a weight,
//! never a value. Here a person reviews one in Decisions, from one read, `duplicate`: the two records side by side, the
//! values that match and differ and where each came from, and what merging would do. They confirm it, and the two
//! become one the way the sync joins records (`sepia_schema::merges::fold`), or reject it, and the pair is never
//! suggested again. `undo_merge` splits a merged record again, whether a person confirmed the merge or the sync made it
//! from an exact identity, and the two are then kept apart.
//!
//! The guard:
//! - A possible duplicate shows only to someone who may read both records, and only from what they may read: a match
//!   on a property they can't read isn't shown, and the score is worked out without it, so it gives nothing away. One
//!   whose readable score falls short isn't shown either. Otherwise it isn't there, in the queue, its counts, Home or a
//!   digest, which all read the queue.
//! - A merge never lowers what a record needs: it stays at least at the level of the record folded into it
//!   (`sepia.merges.level`). Both are of one type, so they need the same compartments. Undoing a merge works both
//!   records' levels out again, so each is back at its own clearance.
//! - Only a person confirms, rejects or undoes, never an agent or the copilot, and each is a call in the audit log.
//!   Nothing is written to any source system: a merge is Sepia's own view of which records are one.

use super::*;
use sepia_schema::merges::{self, Fold, SUGGEST_AT};

/// How many of a record's linked records are counted at most, for what moves with a merge.
const MOST_LINKS_SHOWN: usize = 20;

/// How many suggestions are read from the store at a time, while those the reader may review are picked out.
pub(super) const PAGE: i64 = 100;

fn people_only(call: &Call<'_>) -> Result<(), Refusal> {
    if call.actor.kind == "person" && call.actor.via.is_none() {
        return Ok(());
    }
    Err(Refusal::new(
        "people_only",
        "Only a person confirms or rejects a possible duplicate, or undoes a merge.",
        "Tell the person you work for. It's in their Decisions.",
    ))
}

fn no_such_duplicate() -> Refusal {
    Refusal::new("not_found", "There's no such possible duplicate, or you can't read both of its records.", "Use `decisions` with kind `duplicate` to see the ones you may review.")
}

fn could_not(what: &str) -> Refusal {
    Refusal::new("not_done", format!("{what} didn't work, so nothing changed."), "Try again. If it keeps failing, tell whoever runs Sepia.")
}

/// A or an, before a word.
fn article(word: &str) -> &'static str {
    if word.starts_with(['a', 'e', 'i', 'o', 'u']) { "an" } else { "a" }
}

/// A possible duplicate as it's kept, with its records as they're called now.
struct Stored {
    id: i64,
    ty: String,
    a: String,
    b: String,
    reasons: Vec<Value>,
    state: String,
    found_at: String,
    decided_by: Option<String>,
    decided_at: Option<String>,
    note: Option<String>,
}

/// What a reader is given of a possible duplicate's reasons: only those on what they may read, the score from those,
/// and the strongest of them.
struct Readable {
    reasons: Vec<Value>,
    score: f64,
}

impl<'a> Engine<'a> {
    /// Whether records of a type can be one: it has an `identity`, or several bindings read it. Only there does the
    /// sync join rows into one record, so only there does a merge stay joined.
    pub(crate) fn merges_type(&self, ty: &str) -> bool {
        let Some(t) = self.object_type(ty) else { return false };
        let bound = self.compiled.bindings.as_ref().map(|b| b.bindings.iter().filter(|x| x.object_type == ty).count()).unwrap_or(0);
        !t.identity.is_empty() || bound > 1
    }

    fn readable_reasons(&self, call: &Call<'_>, ty: &str, reasons: &[Value]) -> Readable {
        let shown: Vec<Value> = reasons
            .iter()
            .filter(|r| r["property"].as_str().is_some_and(|p| call.actor.clearance.covers(&self.checker.member_need(ty, p))))
            .map(|r| {
                let mut r = r.clone();
                if let Some(o) = r.as_object_mut() {
                    o.remove("weight");
                }
                r
            })
            .collect();
        let weights = reasons
            .iter()
            .filter(|r| r["property"].as_str().is_some_and(|p| call.actor.clearance.covers(&self.checker.member_need(ty, p))))
            .filter_map(|r| r["weight"].as_f64());
        let score = (merges::score(weights) * 100.0).round() / 100.0;
        Readable { reasons: shown, score }
    }

    /// What a possible duplicate is, in Sepia's words, from the strongest match the reader may read.
    fn duplicate_title(&self, ty: &str, reasons: &[Value]) -> String {
        let many = super::changes::plural_words(ty).to_lowercase();
        let first = |kind: &str| reasons.iter().find(|r| r["kind"] == kind);
        if let Some(r) = first("identifier") {
            let property = words_of_name(r["property"].as_str().unwrap_or_default());
            return format!("Two {many} share {} {property}", article(&property));
        }
        if let Some(r) = first("name") {
            return if r["how"] == "same" { format!("Two {many} have the same name") } else { format!("Two {many} have similar names") };
        }
        if let Some(r) = first("address") {
            return if r["how"] == "same" { format!("Two {many} are at the same place") } else { format!("Two {many} are near each other") };
        }
        format!("Two {many} may be one")
    }

    /// The open possible duplicates the actor may review, oldest first, each as the queue shows it, and whether there
    /// were more than `most`. One about a record they can't read isn't there, and nothing counts it.
    pub(crate) fn duplicates_waiting(&mut self, call: &mut Call<'_>, most: i64) -> Result<(Vec<(String, Value)>, bool), Refusal> {
        let there = self.rows("SELECT to_regclass('sepia.duplicates') IS NOT NULL", &[])?;
        if !there.first().is_some_and(|r| r.get::<_, bool>(0)) {
            return Ok((Vec::new(), false));
        }
        let types: Vec<String> = self.rows("SELECT DISTINCT object_type FROM sepia.duplicates WHERE state = 'open' ORDER BY 1", &[])?.iter().map(|r| r.get(0)).collect();
        let level = call.actor.clearance.level as i32;
        let mut out = Vec::new();
        let mut more = false;
        for ty in types {
            if !self.can_read_type(call.actor, &ty) {
                continue;
            }
            // One that matched only on what the reader can't read is left out before anything is counted, so it
            // can't make the queue say there are more. They're read a page at a time until one more than `most` is kept.
            let (mut kept, mut offset) = (0_i64, 0_i64);
            'pages: loop {
                let rows = self.rows(
                    &format!(
                        "SELECT d.id, a._id, b._id, d.reasons, d.found_at::text
                         FROM sepia.duplicates d
                         LEFT JOIN sepia.merges ma ON ma.object_type = d.object_type AND ma.from_id = d.a_id
                         LEFT JOIN sepia.merges mb ON mb.object_type = d.object_type AND mb.from_id = d.b_id
                         JOIN {t} a ON a._id = COALESCE(ma.into_id, d.a_id)
                         JOIN {t} b ON b._id = COALESCE(mb.into_id, d.b_id)
                         WHERE d.object_type = $1 AND d.state = 'open' AND a._id <> b._id AND a._level <= $2 AND b._level <= $2
                         ORDER BY d.found_at, d.id LIMIT {PAGE} OFFSET {offset}",
                        t = table(&ty),
                    ),
                    &[&ty, &level],
                )?;
                for row in &rows {
                    let reasons: Vec<Value> = row.get::<_, Value>(3).as_array().cloned().unwrap_or_default();
                    let readable = self.readable_reasons(call, &ty, &reasons);
                    if readable.score < SUGGEST_AT {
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
                        json!({ "object": format!("{ty}/{a}"), "title": self.title_of(call, &ty, &a)? }),
                        json!({ "object": format!("{ty}/{b}"), "title": self.title_of(call, &ty, &b)? }),
                    ];
                    let view = json!({
                        "key": format!("duplicate:{id}"),
                        "kind": "duplicate",
                        "title": self.duplicate_title(&ty, &readable.reasons),
                        "type": ty,
                        "records": records,
                        "score": readable.score,
                        "from": { "kind": "sepia" },
                        "opens": { "duplicate": id },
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

    /// One possible duplicate, if the actor may read both of its records and enough of what matched.
    fn one_duplicate(&mut self, call: &mut Call<'_>, id: i64, lock: bool) -> Result<(Stored, Readable), Refusal> {
        let lock = if lock { " FOR UPDATE OF d" } else { "" };
        let rows = self.rows(
            &format!(
                "SELECT d.object_type, COALESCE(ma.into_id, d.a_id), COALESCE(mb.into_id, d.b_id), d.reasons, d.state, d.found_at::text, d.decided_by, d.decided_at::text, d.note
                 FROM sepia.duplicates d
                 LEFT JOIN sepia.merges ma ON ma.object_type = d.object_type AND ma.from_id = d.a_id
                 LEFT JOIN sepia.merges mb ON mb.object_type = d.object_type AND mb.from_id = d.b_id
                 WHERE d.id = $1{lock}"
            ),
            &[&id],
        )?;
        let row = rows.first().ok_or_else(no_such_duplicate)?;
        let stored = Stored {
            id,
            ty: row.get(0),
            a: row.get(1),
            b: row.get(2),
            reasons: row.get::<_, Value>(3).as_array().cloned().unwrap_or_default(),
            state: row.get(4),
            found_at: row.get(5),
            decided_by: row.get(6),
            decided_at: row.get(7),
            note: row.get(8),
        };
        if !self.can_read_type(call.actor, &stored.ty) {
            return Err(no_such_duplicate());
        }
        let level = call.actor.clearance.level as i32;
        for record in [&stored.a, &stored.b] {
            if self.rows(&format!("SELECT 1 FROM {} WHERE _id = $1 AND _level <= $2", table(&stored.ty)), &[record, &level])?.is_empty() {
                return Err(no_such_duplicate());
            }
        }
        let readable = self.readable_reasons(call, &stored.ty, &stored.reasons);
        if readable.score < SUGGEST_AT {
            return Err(no_such_duplicate());
        }
        call.records.push(format!("{}/{}", stored.ty, stored.a));
        call.records.push(format!("{}/{}", stored.ty, stored.b));
        Ok((stored, readable))
    }

    /// One of the two records, as the decision view shows it: its values the reader may read, where each came from, its
    /// links and Sepia's own things on it, as they'd move with a merge.
    fn duplicate_side(&mut self, call: &mut Call<'_>, ty: &str, id: &str) -> Result<Value, Refusal> {
        let t = self.object_type(ty).expect("the caller checked");
        let object = format!("{ty}/{id}");
        let title = self.title_of(call, ty, id)?;
        let mut columns = Vec::new();
        for name in t.properties.keys() {
            columns.push(self.column(call, ty, "r", name, name, true)?);
        }
        let values = self.select_one(call, ty, id, &object, &columns)?;
        let state = self.rows(&format!("SELECT r._level, r._first_sync, s.started_at::text FROM {} r LEFT JOIN sepia.syncs s ON s.id = r._first_sync WHERE r._id = $1", table(ty)), &[&id])?;
        let (level, first_sync, first_seen): (i32, i64, Option<String>) = state.first().map(|r| (r.get(0), r.get(1), r.get(2))).ok_or_else(Refusal::not_found)?;
        let mut out = json!({ "object": object, "title": title, "values": values, "first_seen": first_seen });
        self.provenance(call, ty, id, &mut out)?;
        // What links to it and what it links to, counting only records the reader may read.
        let links = self.open_links(call, ty, id, &object)?;
        let mut counted = Map::new();
        if let Some(links) = links.as_object() {
            for (name, value) in links {
                let n = match value {
                    Value::Null => 0,
                    Value::Object(o) if o.contains_key("withheld") => continue,
                    Value::Object(o) if o.contains_key("count") => o["count"].as_i64().unwrap_or(0),
                    _ => 1,
                };
                if n > 0 && counted.len() < MOST_LINKS_SHOWN {
                    counted.insert(name.clone(), json!(n));
                }
            }
        }
        out["links"] = Value::Object(counted);
        let flags = self.open_flags(call, ty, id)?;
        let proposals = self.proposals_on(call, ty, id)?;
        out["own"] = json!({ "signals": flags.as_array().map_or(0, Vec::len), "proposals": proposals.as_array().map_or(0, Vec::len) });
        out["level_rank"] = json!(level);
        out["first_sync"] = json!(first_sync);
        Ok(out)
    }

    /// The decision view for a possible duplicate: the two records side by side, what matched, and what merging does.
    pub(super) fn duplicate(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        let id = args.get("id").and_then(Value::as_i64).ok_or_else(|| Refusal::new("missing_argument", "Say which possible duplicate, with `id`.", "Give its number, from `decisions`."))?;
        let (stored, readable) = self.one_duplicate(call, id, false)?;
        let ty = stored.ty.clone();
        let mut out = json!({
            "id": stored.id,
            "object": format!("Duplicate/{}", stored.id),
            "type": ty,
            "title": self.duplicate_title(&ty, &readable.reasons),
            "state": stored.state,
            "found_at": stored.found_at,
            "score": readable.score,
            "reasons": readable.reasons,
        });
        if stored.state != "open" || stored.a == stored.b {
            out["decided"] = json!({ "by": stored.decided_by, "at": stored.decided_at, "note": stored.note.map(|n| untrusted(json!(n))) });
            out["records"] = json!([format!("{ty}/{}", stored.a), format!("{ty}/{}", stored.b)]);
            return Ok(out);
        }
        let a = self.duplicate_side(call, &ty, &stored.a)?;
        let b = self.duplicate_side(call, &ty, &stored.b)?;
        let t = self.object_type(&ty).expect("one_duplicate checked");

        // Each property, the ones that matched first, with both values as the reader may read them. Whether two values
        // are the same is only said when both can be read.
        let matched: Vec<String> = readable.reasons.iter().filter_map(|r| r["property"].as_str().map(str::to_string)).collect();
        let mut names: Vec<String> = matched.clone();
        names.dedup();
        names.extend(t.properties.keys().filter(|n| !matched.contains(n)).cloned());
        let mut compare = Vec::new();
        for name in &names {
            let (x, y) = (&a["values"][name], &b["values"][name]);
            if x.is_null() && y.is_null() {
                continue;
            }
            let hidden = |v: &Value| v.get("withheld").is_some();
            let mut row = json!({ "property": name, "a": x, "b": y });
            if let Some(r) = readable.reasons.iter().find(|r| r["property"] == name.as_str()) {
                row["kind"] = r["kind"].clone();
                row["how"] = r["how"].clone();
            }
            if !hidden(x) && !hidden(y) && !x.is_null() && !y.is_null() {
                row["same"] = json!(x == y);
            }
            row["from_a"] = a["value_sources"][name].clone();
            row["from_b"] = b["value_sources"][name].clone();
            compare.push(row);
        }

        // What merging does: the older record stays, as the sync's own merges do, and takes what it doesn't hold.
        let (keep, fold) = if (a["first_sync"].as_i64(), stored.a.as_str()) <= (b["first_sync"].as_i64(), stored.b.as_str()) { (&a, &b) } else { (&b, &a) };
        let takes: Vec<String> = names
            .iter()
            .filter(|n| {
                let (k, f) = (&keep["values"][n.as_str()], &fold["values"][n.as_str()]);
                k.is_null() && !f.is_null() && f.get("withheld").is_none()
            })
            .cloned()
            .collect();
        let moving: i64 = fold["links"].as_object().map(|l| l.values().filter_map(Value::as_i64).sum()).unwrap_or(0);
        let levels = &self.compiled.ontology.levels;
        let higher = a["level_rank"].as_i64().unwrap_or(0).max(b["level_rank"].as_i64().unwrap_or(0)) as usize;
        out["merge"] = json!({
            "keeps": keep["object"],
            "folds": fold["object"],
            "takes": takes,
            "links_move": moving,
            "own_move": fold["own"],
            "needs": levels.get(higher).cloned(),
            "possible": self.merges_type(&ty),
        });
        let mut sides = Vec::new();
        for mut side in [a, b] {
            if let Some(o) = side.as_object_mut() {
                for internal in ["level_rank", "first_sync"] {
                    o.remove(internal);
                }
            }
            sides.push(side);
        }
        out["records"] = json!(sides);
        out["compare"] = json!(compare);
        out["you_can_decide"] = json!(call.actor.kind == "person" && call.actor.via.is_none());
        Ok(out)
    }

    /// Confirms a possible duplicate, and the two records become one, or rejects it, and it's never suggested again.
    pub(super) fn decide_duplicate(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        people_only(call)?;
        let id = args.get("id").and_then(Value::as_i64).ok_or_else(|| Refusal::new("missing_argument", "Say which possible duplicate, with `id`.", "Give its number, from `decisions`."))?;
        let decision = string_arg(args, "decision")?;
        let note = optional_string(args, "note").map(|n| n.chars().take(2000).collect::<String>());
        let (stored, _) = self.one_duplicate(call, id, true)?;
        if stored.state != "open" || stored.a == stored.b {
            return Err(Refusal::new("already_decided", "This possible duplicate has been decided already.", "Open the merged record to see it, or undo the merge there."));
        }
        let ty = stored.ty.clone();
        match decision {
            "reject" => {
                self.rows("UPDATE sepia.duplicates SET state = 'rejected', decided_by = $2, decided_at = now(), note = $3 WHERE id = $1", &[&id, &call.actor.id, &note])?;
                Ok(json!({ "id": id, "state": "rejected" }))
            }
            "merge" => {
                if !self.merges_type(&ty) {
                    return Err(Refusal::new(
                        "cant_merge",
                        "Records of this type can't be one, so a merge wouldn't last past the next sync.",
                        "Give the type an `identity` in the model first.",
                    ));
                }
                // The older record stays, as when the sync joins records.
                let rows = self.rows(&format!("SELECT _id FROM {} WHERE _id = ANY($1) ORDER BY _first_sync, _id", table(&ty)), &[&vec![stored.a.clone(), stored.b.clone()]])?;
                let ids: Vec<String> = rows.iter().map(|r| r.get(0)).collect();
                let [keep, fold] = ids.as_slice() else { return Err(no_such_duplicate()) };
                let compiled = self.compiled;
                let ontology = &compiled.ontology;
                let by = call.actor.id.clone();
                let mark = self.history_mark().map_err(|_| could_not("The merge"))?;
                merges::start_merging(&mut self.client).map_err(|_| could_not("The merge"))?;
                self.rows("INSERT INTO merging (from_id, into_id) VALUES ($1, $2)", &[fold, keep])?;
                merges::fold(&mut self.client, ontology, &ty, &Fold { sync: None, by: Some(&by), duplicate: Some(id) }).map_err(|_| could_not("The merge"))?;
                sepia_schema::apply_levels(&mut self.client, ontology, None).map_err(|_| could_not("The merge"))?;
                self.search_follows(mark).map_err(|_| could_not("The merge"))?;
                self.rows("UPDATE sepia.duplicates SET state = 'confirmed', decided_by = $2, decided_at = now(), note = $3 WHERE id = $1", &[&id, &by, &note])?;
                Ok(json!({ "id": id, "state": "confirmed", "object": format!("{ty}/{keep}"), "merged": format!("{ty}/{fold}") }))
            }
            other => Err(Refusal::new("bad_decision", format!("`{other}` isn't a way to decide a possible duplicate."), "Use merge or reject.")),
        }
    }

    /// Undoes a merge: the record folded into `object` is its own again, at its own clearance, and the two are kept
    /// apart from then on.
    pub(super) fn undo_merge(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        people_only(call)?;
        let (ty, into) = self.visible(call, string_arg(args, "object")?)?;
        let ty = ty.to_string();
        let merged = string_arg(args, "merged")?;
        let merged = merged.strip_prefix(&format!("{ty}/")).unwrap_or(merged).to_string();
        let current = self.current_id(&ty, &merged)?;
        if merged == into || current != into {
            return Err(Refusal::new("not_merged", "That record isn't merged into this one.", "Open the merged record, and undo one of the records it shows it was merged from."));
        }
        call.records.push(format!("{ty}/{into}"));
        call.records.push(format!("{ty}/{merged}"));
        let compiled = self.compiled;
        let mark = self.history_mark().map_err(|_| could_not("Undoing the merge"))?;
        let split = merges::split(&mut self.client, &compiled.ontology, &ty, &merged, &call.actor.id).map_err(|_| could_not("Undoing the merge"))?;
        self.search_follows(mark).map_err(|_| could_not("Undoing the merge"))?;
        // Only the links the person may read are counted: the link itself, and the records at both its ends.
        let level = call.actor.clearance.level as i32;
        let mut shown = 0;
        for l in &split.links {
            let known = self.object_type(&l.from_type).is_some() && self.object_type(&l.to_type).is_some();
            if !known || !self.can_read_type(call.actor, &l.from_type) || !self.can_read_type(call.actor, &l.to_type) || !call.actor.clearance.covers(&self.checker.member_need(&l.from_type, &l.link)) {
                continue;
            }
            let ends = self.rows(
                &format!("SELECT 1 FROM {} a, {} b WHERE a._id = $1 AND b._id = $2 AND a._level <= $3 AND b._level <= $3", table(&l.from_type), table(&l.to_type)),
                &[&l.from_id, &l.to_id, &level],
            )?;
            if !ends.is_empty() {
                shown += 1;
            }
        }
        Ok(json!({ "object": format!("{ty}/{}", split.from), "restored": format!("{ty}/{merged}"), "values_restored": split.restored, "links_restored": shown }))
    }

    /// The records merged into this one, for its dossier: when, and who if a person merged them. The reader may read
    /// the merged record, which needs at least each folded record's level, so naming them says nothing more.
    pub(crate) fn merges_into(&mut self, call: &Call<'_>, ty: &str, id: &str, upto: &str) -> Result<Vec<Value>, Refusal> {
        let rows = self.rows(
            &format!(
                "SELECT m.from_id, m.merged_by, COALESCE(m.merged_at, s.started_at)::text FROM sepia.merges m LEFT JOIN sepia.syncs s ON s.id = m.sync_id
                 WHERE m.object_type = $1 AND m.into_id = $2{upto} ORDER BY m.from_id"
            ),
            &[&ty, &id],
        )?;
        let person = call.actor.kind == "person" && call.actor.via.is_none();
        Ok(rows
            .iter()
            .map(|r| {
                let mut merge = json!({ "object": format!("{ty}/{}", r.get::<_, String>(0)), "by": r.get::<_, Option<String>>(1), "at": r.get::<_, Option<String>>(2) });
                if person {
                    merge["can_undo"] = json!(true);
                }
                merge
            })
            .collect())
    }
}

/// The tools this answers, as the toolkit lists and runs them (see `crate::tools::Tool`).
pub(crate) const TOOLS: &[Tool] = &[
    Tool::unlisted("duplicate", |e, c, a| e.duplicate(c, a)),
    Tool::unlisted("decide_duplicate", |e, c, a| e.decide_duplicate(c, a)),
    Tool::unlisted("undo_merge", |e, c, a| e.undo_merge(c, a)),
];
