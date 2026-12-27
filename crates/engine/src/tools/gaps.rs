//! Gaps: what an agent, the copilot or an outside client needed and couldn't find in the model, such
//! as a link that isn't there, a measure nobody defined or an action the model lacks. Whoever looks after the model
//! sees them in Build, grouped when several say the same thing, and can start a change to the model from each, with
//! Sepia's draft of what to ask for.
//!
//! - A gap is kept at the clearance of whoever reported it, since what it says may come from what they read. It's shown,
//!   and counted, only to someone with Build whose clearance covers that, and who may read the type and the record it
//!   names now. The rest aren't named or counted.
//! - Gaps say the same thing when they're of the same kind, about the same type, and give the same name. The same
//!   reporter saying it again counts again, rather than adding a gap.
//! - What a gap says is a model's words, read by people and perhaps by a model over MCP, so it comes back marked as
//!   untrusted text.
//! - Sepia's draft of a change from a group is written for the model set for modelling: the words of a gap above that
//!   model's clearance stay out of it, and the change keeps the clearance its words need, so the worker drafts it only
//!   with a model cleared for that (see `gap_draft`). A model is cleared for a level, as in the copilot's and agents'
//!   loop.

use super::*;
use crate::actors::Actor;
use sepia_ontology::check::Need;

/// What a gap can be about.
pub const KINDS: [&str; 6] = ["link", "value", "measure", "action", "type", "other"];

const LONGEST_WHAT: usize = 500;
const LONGEST_WHY: usize = 1000;
const LONGEST_NAME: usize = 64;
/// How many of a group's latest reports it shows in full. The rest are counted.
const REPORTS_SHOWN: usize = 5;
/// How many groups whose change is drafted stay on the list, newest first.
const DRAFTED_SHOWN: usize = 20;

pub(super) fn report_definition() -> Value {
    json!({
        "name": "report_gap",
        "description": "Says what you needed and couldn't find in the model: a link that isn't there, a value or measure nobody defined, an action the model lacks, or a type it doesn't have. It goes to whoever looks after the model, who can have Sepia draft the change it asks for. Check with orient and search_model first, since what you can't read isn't shown to you, then report it and carry on with what you can do. Give the name it would have, so reports of the same thing are counted together. Saying it again counts again, and adds nothing new. What you write is kept at your clearance.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "kind": { "type": "string", "enum": KINDS, "description": "What's missing." },
                "type": { "type": "string", "description": "The type it belongs on or starts from, if any, such as Supplier." },
                "name": { "type": "string", "description": "What it would be called, in lower_snake_case, such as usual_lead_time_days." },
                "what": { "type": "string", "description": "What you needed, in a sentence." },
                "why": { "type": "string", "description": "What you needed it for, in a few sentences." },
                "object": { "type": "string", "description": "A record you were working on when you needed it, written Type/id." }
            },
            "required": ["kind", "what", "why"]
        }
    })
}


/// A name a gap gives: lower_snake_case, starting with a letter.
fn is_a_name(name: &str) -> bool {
    name.len() <= LONGEST_NAME && name.starts_with(|c: char| c.is_ascii_lowercase()) && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

/// The words a gap with no name is grouped by: its first few words that say something, so the same sentence in other
/// capitals or punctuation is the same gap.
fn words_key(what: &str) -> String {
    tokens(what).into_iter().take(6).collect::<Vec<_>>().join("_")
}

/// One gap, as the store keeps it.
pub(crate) struct Gap {
    pub id: i64,
    pub key: String,
    pub kind: String,
    pub ty: Option<String>,
    pub name: Option<String>,
    pub object: Option<String>,
    pub what: String,
    pub why: String,
    pub by: String,
    pub by_kind: String,
    pub need: Need,
    pub times: i32,
    pub reported_at: String,
    pub last_at: String,
    pub change: Option<String>,
}

const GAP: &str = "SELECT id, key, kind, object_type, name, object, what, why, reported_by, reporter_kind, level, compartments, times, reported_at::text, last_reported_at::text, change FROM sepia.gaps";

fn gap(r: &postgres::Row) -> Gap {
    Gap {
        id: r.get(0),
        key: r.get(1),
        kind: r.get(2),
        ty: r.get(3),
        name: r.get(4),
        object: r.get(5),
        what: r.get(6),
        why: r.get(7),
        by: r.get(8),
        by_kind: r.get(9),
        need: Need { level: r.get::<_, i32>(10).max(0) as usize, compartments: r.get::<_, Vec<String>>(11).into_iter().collect() },
        times: r.get(12),
        reported_at: r.get(13),
        last_at: r.get(14),
        change: r.get(15),
    }
}

/// What a kind of gap is, in words, with its article.
fn kind_words(kind: &str) -> &'static str {
    match kind {
        "link" => "a link",
        "value" => "a value",
        "measure" => "a measure",
        "action" => "an action",
        "type" => "a type",
        _ => "something",
    }
}

/// A name in words: `usual_lead_time_days` is "usual lead time days".
fn spaced(name: &str) -> String {
    name.replace('_', " ")
}

/// What a group of gaps asks for, in one line, as its change is called.
fn headline(kind: &str, ty: Option<&str>, name: Option<&str>) -> String {
    let what = kind_words(kind);
    match (kind, ty, name) {
        ("type", _, Some(name)) => format!("Add a type: {}", spaced(name)),
        ("other", Some(ty), Some(name)) => format!("Add {} to {ty}", spaced(name)),
        ("other", None, Some(name)) => format!("Add {}", spaced(name)),
        (_, Some(ty), Some(name)) => format!("Add {what} on {ty}: {}", spaced(name)),
        (_, Some(ty), None) => format!("Add {what} on {ty} that agents couldn't find"),
        (_, None, Some(name)) => format!("Add {what}: {}", spaced(name)),
        (_, None, None) => format!("Add {what} that agents couldn't find"),
    }
}

/// Sepia's draft of the change a group of gaps asks for, and what it needs.
pub(crate) struct GapDraft {
    /// What the change is for, as the model drafting it reads it. Its first line is what the change is called.
    pub goal: String,
    /// The level its words need, so the worker drafts it only with a model cleared for that.
    pub level: usize,
    /// The gaps it was drafted from, which the change then answers.
    pub ids: Vec<i64>,
    /// How many of the group's reports were above the model, so their words stayed out.
    pub left_out: usize,
}

impl<'a> Engine<'a> {
    /// Reports a gap, as whoever is calling: an agent, the copilot for its person, or anyone over MCP.
    pub(super) fn report_gap(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        let kind = string_arg(args, "kind")?;
        if !KINDS.contains(&kind) {
            return Err(Refusal::new("bad_kind", format!("`{kind}` isn't a kind of gap."), format!("Give `kind` as one of {}.", KINDS.join(", "))));
        }
        let mut ty = optional_string(args, "type").map(str::to_string);
        if let Some(ty) = &ty {
            self.readable_type(call, ty)?;
        }
        let name = optional_string(args, "name").map(str::trim);
        if let Some(name) = name
            && !is_a_name(name)
        {
            return Err(Refusal::new("bad_name", format!("`{name}` isn't a name."), format!("Give `name` in lower_snake_case, starting with a letter, at most {LONGEST_NAME} characters, such as usual_lead_time_days.")));
        }
        let object = match optional_string(args, "object") {
            Some(object) => {
                let (of, id) = self.visible(call, object)?;
                let object = format!("{of}/{id}");
                call.records.push(object.clone());
                if ty.is_none() {
                    ty = Some(of.to_string());
                }
                Some(object)
            }
            None => None,
        };
        let what = string_arg(args, "what")?.trim().to_string();
        let why = string_arg(args, "why")?.trim().to_string();
        if what.chars().count() > LONGEST_WHAT || why.chars().count() > LONGEST_WHY {
            return Err(Refusal::new("too_long", format!("`what` takes at most {LONGEST_WHAT} characters, and `why` at most {LONGEST_WHY}."), "Say it shorter."));
        }
        let grouped_by = name.map(str::to_string).unwrap_or_else(|| words_key(&what));
        let key = format!("{kind}:{}:{grouped_by}", ty.as_deref().unwrap_or_default());
        let actor = call.actor;
        let by_kind = if actor.kind == "person" && actor.via.is_some() { "copilot" } else { actor.kind.as_str() };
        let level = actor.clearance.level as i32;
        let compartments: Vec<String> = actor.clearance.compartments.iter().cloned().collect();
        // The same reporter saying the same thing again, at the same clearance, while nothing has come of it yet.
        let again = self.rows(
            "UPDATE sepia.gaps SET times = times + 1, last_reported_at = now(), what = $5, why = $6, object = COALESCE($7, object)
             WHERE id = (SELECT id FROM sepia.gaps WHERE reported_by = $1 AND key = $2 AND level = $3 AND compartments = $4 AND change IS NULL AND set_aside_at IS NULL ORDER BY id DESC LIMIT 1)
             RETURNING id",
            &[&actor.id, &key, &level, &compartments, &what, &why, &object],
        )?;
        let (id, said_before) = match again.first() {
            Some(row) => (row.get::<_, i64>(0), true),
            None => {
                let row = self.rows(
                    "INSERT INTO sepia.gaps (key, kind, object_type, name, object, what, why, reported_by, reporter_kind, via, level, compartments)
                     VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12) RETURNING id",
                    &[&key, &kind, &ty, &name, &object, &what, &why, &actor.id, &by_kind, &actor.via, &level, &compartments],
                )?;
                (row[0].get::<_, i64>(0), false)
            }
        };
        Ok(json!({
            "gap": id,
            "reported": true,
            "said_before": said_before,
            "note": "Whoever looks after the model will see it. Carry on with what you can do, and say in your answer what you couldn't.",
        }))
    }

    /// Whether the reader may see a gap: their clearance covers its reporter's, and they may read the type and the
    /// record it names now.
    fn may_see_gap(&mut self, reader: &Actor, g: &Gap) -> Result<bool, Refusal> {
        if !reader.clearance.covers(&g.need) {
            return Ok(false);
        }
        if let Some(ty) = &g.ty
            && !self.can_read_type(reader, ty)
        {
            return Ok(false);
        }
        match g.object.as_deref().and_then(|o| o.split_once('/')) {
            Some((ty, id)) => self.may_read_record(reader, ty, id),
            None => Ok(true),
        }
    }

    /// The gaps the reader may see, with `sql`'s conditions, oldest first. Those they can't are on the audit line as
    /// withheld, and nowhere else.
    fn gaps_seen(&mut self, call: &mut Call<'_>, conditions: &str, params: &[&(dyn postgres::types::ToSql + Sync)]) -> Result<Vec<Gap>, Refusal> {
        let all: Vec<Gap> = self.rows(&format!("{GAP} WHERE {conditions} ORDER BY id"), params)?.iter().map(gap).collect();
        let mut seen = Vec::new();
        for g in all {
            if self.may_see_gap(call.actor, &g)? {
                seen.push(g);
            } else {
                call.withheld.push(format!("gap:{}", g.id));
            }
        }
        Ok(seen)
    }

    /// Every group of gaps the reader may see, for Build: those still open, then those a change was started from.
    pub(super) fn gaps(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        if !self.looks_after_the_model(call)? {
            return Err(Self::not_a_model_manager());
        }
        let only = optional_string(args, "key");
        let seen = match only {
            Some(key) => self.gaps_seen(call, "set_aside_at IS NULL AND key = $1", &[&key])?,
            None => self.gaps_seen(call, "set_aside_at IS NULL", &[])?,
        };
        let model = self.modelling_clearance()?;
        // One group for each thing said, with nothing come of it yet, and one for each change started from it.
        let mut groups: Vec<(String, Option<String>, Vec<&Gap>)> = Vec::new();
        for g in &seen {
            match groups.iter_mut().find(|(key, change, _)| *key == g.key && *change == g.change) {
                Some((_, _, list)) => list.push(g),
                None => groups.push((g.key.clone(), g.change.clone(), vec![g])),
            }
        }
        let mut open = Vec::new();
        let mut drafted = Vec::new();
        for (key, change, list) in &groups {
            let mut group = group_view(key, list);
            match change {
                None => {
                    let draft = self.draft_from(list, model.as_ref());
                    group["draft"] = json!({
                        "text": draft.goal,
                        "left_out": draft.left_out,
                        "model": model.as_ref().map(|need| self.compiled.ontology.levels.get(need.level).cloned()),
                    });
                    open.push(group);
                }
                Some(name) => {
                    let state: Option<String> = self.rows("SELECT state FROM sepia.onboardings WHERE name = $1", &[name])?.first().map(|r| r.get(0));
                    group["change"] = json!({ "name": name, "state": state });
                    drafted.push(group);
                }
            }
        }
        let by_latest = |a: &Value, b: &Value| b["last_reported_at"].as_str().cmp(&a["last_reported_at"].as_str());
        open.sort_by(|a, b| b["reports"].as_i64().cmp(&a["reports"].as_i64()).then_with(|| by_latest(a, b)));
        drafted.sort_by(by_latest);
        drafted.truncate(DRAFTED_SHOWN);
        let reports: i64 = open.iter().filter_map(|g| g["reports"].as_i64()).sum();
        Ok(json!({ "open": open, "drafted": drafted, "reports": reports }))
    }

}

/// One group of gaps as the reader may see it: what it asks for, who said it, and why.
fn group_view(key: &str, list: &[&Gap]) -> Value {
    {
        let first = list[0];
        let reports: i64 = list.iter().map(|g| g.times as i64).sum();
        let mut reporters: Vec<Value> = Vec::new();
        for g in list {
            let who = json!({ "id": g.by, "kind": g.by_kind });
            if !reporters.contains(&who) {
                reporters.push(who);
            }
        }
        let mut latest: Vec<&&Gap> = list.iter().collect();
        latest.sort_by(|a, b| b.last_at.cmp(&a.last_at));
        let said: Vec<Value> = latest
            .iter()
            .take(REPORTS_SHOWN)
            .map(|g| json!({ "by": g.by, "by_kind": g.by_kind, "what": untrusted(json!(g.what)), "why": untrusted(json!(g.why)), "object": g.object, "times": g.times, "at": g.last_at }))
            .collect();
        let mut records: Vec<String> = Vec::new();
        for object in list.iter().filter_map(|g| g.object.clone()) {
            if !records.contains(&object) {
                records.push(object);
            }
        }
        json!({
            "key": key,
            "kind": first.kind,
            "type": first.ty,
            "name": first.name,
            "title": headline(&first.kind, first.ty.as_deref(), first.name.as_deref()),
            "reports": reports,
            "reporters": reporters,
            "first_reported_at": list.iter().map(|g| g.reported_at.as_str()).min(),
            "last_reported_at": list.iter().map(|g| g.last_at.as_str()).max(),
            "said": said,
            "more_said": list.len().saturating_sub(REPORTS_SHOWN),
            "records": records,
        })
    }
}

impl<'a> Engine<'a> {
    /// What the model set for modelling is cleared for, if one is set: its highest level and its compartments.
    pub(crate) fn modelling_clearance(&mut self) -> Result<Option<Need>, Refusal> {
        let levels = self.compiled.ontology.levels.clone();
        sepia_gateway::for_job(&mut self.client, &levels, "modelling")
            .map(|endpoint| endpoint.map(|e| Need { level: e.highest_level, compartments: e.compartments.into_iter().collect() }))
            .map_err(|why| Refusal::new("store_unavailable", format!("Sepia couldn't read which model drafts changes: {why}"), "Try again, and tell whoever runs Sepia if it keeps happening."))
    }

    /// Whether a model cleared for `model` may read what a gap says. A model's endpoint is cleared for a level and
    /// compartments, as in the copilot's and agents' loop, so what its reporter read at is what counts. With no model
    /// set yet, every gap is, and the change keeps what its words need, which the model set later has to be cleared for.
    fn model_may_read(g: &Gap, model: Option<&Need>) -> bool {
        model.is_none_or(|cleared| cleared.covers(&g.need))
    }

    /// Sepia's draft of the change a group of gaps asks for, written for a model cleared up to `model`.
    fn draft_from(&self, list: &[&Gap], model: Option<&Need>) -> GapDraft {
        let first = list[0];
        let (cleared, above): (Vec<&&Gap>, Vec<&&Gap>) = list.iter().partition(|g| Self::model_may_read(g, model));
        // The name a gap gives is its reporter's words too, so it's only used when the model may read one that gave it.
        let name = cleared.iter().find_map(|g| g.name.clone());
        let mut goal = headline(&first.kind, first.ty.as_deref(), name.as_deref());
        let times: i32 = list.iter().map(|g| g.times).sum();
        // What documents say has no source to extend the model from, so it's a value Sepia holds itself.
        if list.iter().all(|g| g.by_kind == "documents") {
            goal.push_str("\n\nThe firm's documents say this, and the model has no place for it.");
            for g in cleared.iter().take(REPORTS_SHOWN) {
                goal.push_str(&format!(" {}", sentence(&g.what)));
            }
            goal.push_str("\n\nAdd a property for it that Sepia holds itself, with the unit and kind the documents use, and an action a person sets it with. Leave the sources and their bindings as they are.");
            let level = cleared.iter().map(|g| g.need.level).max().unwrap_or(0);
            return GapDraft { goal, level, ids: list.iter().map(|g| g.id).collect(), left_out: above.len() };
        }
        goal.push_str(&format!(
            "\n\nAgents working with the model needed {} {}that it doesn't have, and said so {}.",
            kind_words(&first.kind),
            first.ty.as_deref().map(|t| format!("on {t} ")).unwrap_or_default(),
            if times == 1 { "once".to_string() } else { format!("{times} times") },
        ));
        if !cleared.is_empty() {
            goal.push_str(" What they said:");
            for g in cleared.iter().take(REPORTS_SHOWN) {
                goal.push_str(&format!("\n- They needed: {} It was for: {}", sentence(&g.what), sentence(&g.why)));
            }
        }
        if !above.is_empty() {
            let n = above.len();
            goal.push_str(&format!("\n{n} more said the same at a clearance above the model drafting this, so {} words aren't here.", if n == 1 { "its" } else { "their" }));
        }
        goal.push_str("\n\nExtend the model so they can find it, from what the sources hold. If the sources don't hold it, say so in `guesses`.");
        let level = cleared
            .iter()
            .map(|g| g.need.level)
            .max()
            .unwrap_or(0);
        GapDraft { goal, level, ids: list.iter().map(|g| g.id).collect(), left_out: above.len() }
    }

    /// Sepia's draft of the change the gaps open under `key` ask for, as `reader` may see them, written for the model
    /// set for modelling. `None` if they may see none of them.
    pub(crate) fn gap_draft(&mut self, reader: &Actor, key: &str) -> Result<Option<GapDraft>, Refusal> {
        let all: Vec<Gap> = self.rows(&format!("{GAP} WHERE key = $1 AND change IS NULL AND set_aside_at IS NULL ORDER BY id"), &[&key])?.iter().map(gap).collect();
        let mut seen = Vec::new();
        for g in all {
            if self.may_see_gap(reader, &g)? {
                seen.push(g);
            }
        }
        if seen.is_empty() {
            return Ok(None);
        }
        let model = self.modelling_clearance()?;
        let list: Vec<&Gap> = seen.iter().collect();
        Ok(Some(self.draft_from(&list, model.as_ref())))
    }

    /// Sets a group of gaps aside, as far as the reader may see it.
    pub(super) fn set_gap_aside(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        if !self.looks_after_the_model(call)? {
            return Err(Self::not_a_model_manager());
        }
        let key = string_arg(args, "key")?.to_string();
        let seen = self.gaps_seen(call, "set_aside_at IS NULL AND change IS NULL AND key = $1", &[&key])?;
        if seen.is_empty() {
            return Err(Refusal::new("not_found", "There are no such gaps.", "Pick a group from Build's list of gaps."));
        }
        let ids: Vec<i64> = seen.iter().map(|g| g.id).collect();
        self.rows("UPDATE sepia.gaps SET set_aside_at = now(), set_aside_by = $2 WHERE id = ANY($1) RETURNING id", &[&ids, &call.actor.id])?;
        Ok(json!({ "set_aside": ids.len() }))
    }

    /// The gaps a change was started from, as the reader may see them: how many said it, and who.
    pub(crate) fn gaps_of_change(&mut self, call: &mut Call<'_>, name: &str) -> Result<Option<Value>, Refusal> {
        let started_from = !self.rows("SELECT 1 FROM sepia.gaps WHERE change = $1 LIMIT 1", &[&name])?.is_empty();
        if !started_from {
            return Ok(None);
        }
        let seen = self.gaps_seen(call, "change = $1", &[&name])?;
        let reports: i64 = seen.iter().map(|g| g.times as i64).sum();
        let mut reporters: Vec<String> = Vec::new();
        for g in &seen {
            if !reporters.contains(&g.by) {
                reporters.push(g.by.clone());
            }
        }
        Ok(Some(json!({ "reports": reports, "reporters": reporters })))
    }
}

/// A report's words as one sentence of a list: on one line, ending in a full stop.
fn sentence(text: &str) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.ends_with(['.', '!', '?']) { line } else { format!("{line}.") }
}

/// Whether a change was started from gaps, so the list says how it started.
pub(crate) fn started_from_gaps(engine: &mut Engine<'_>, name: &str) -> bool {
    engine.rows("SELECT 1 FROM sepia.gaps WHERE change = $1 LIMIT 1", &[&name]).is_ok_and(|r| !r.is_empty())
}

/// The tools this answers, as the toolkit lists and runs them (see `crate::tools::Tool`).
pub(crate) const TOOLS: &[Tool] = &[
    Tool::listed("report_gap", Who::Anyone, 310, report_definition, |e, c, a| e.report_gap(c, a)),
    Tool::listed("gaps", Who::People, 200, gaps_definition, |e, c, a| e.gaps(c, a)),
    Tool::listed("set_gap_aside", Who::People, 210, set_gap_aside_definition, |e, c, a| e.set_gap_aside(c, a)),
];

fn gaps_definition() -> Value {
    json!({
        "name": "gaps",
        "description": "Lists what agents, the copilot and outside clients needed and couldn't find in the model, if you look after the model: grouped when several say the same thing, with who said it and why, Sepia's draft of the change each group asks for, and the change started from it, if there is one. Give `key` for one group.",
        "inputSchema": { "type": "object", "properties": { "key": { "type": "string" } } }
    })
}

fn set_gap_aside_definition() -> Value {
    json!({
        "name": "set_gap_aside",
        "description": "Sets a group of gaps aside, if you look after the model, so it leaves the list without a change. A new report of the same thing brings it back.",
        "inputSchema": { "type": "object", "properties": { "key": { "type": "string" } }, "required": ["key"] }
    })
}
