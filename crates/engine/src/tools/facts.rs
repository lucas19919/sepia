//! What documents say about records, beside what the records hold: a contract that says 21 days on a customer billing
//! gives 30. `crate::facts` reads and compares, and the worker keeps what it finds in `sepia.facts`. Here a person sees
//! it on the document and on the record, and decides in Decisions: use what the document says, keep what the record
//! holds, or say it isn't about this record.
//!
//! The guard:
//! - What a document says shows only to someone who may read the document, the record and the property, all as they are
//!   now. Otherwise it isn't there, in the queue, its counts, Home or a digest.
//! - Only a person decides, never an agent or the copilot, and each is a call in the audit log.
//! - Using a value runs the model's own action that sets it, as the person who decided, with every check, limit and
//!   approval that action has, and the value keeps the passage it was read from. Nothing here writes to a record itself.
//! - A value no action sets can still be seen and kept. It goes by itself once its own system has it right.

use super::*;
use super::object::HAPPENED;
use crate::quotes::{Quote, input_of};
use sepia_ontology::model::{Action, Effect};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// The most a document or a record lists, and one decision takes.
const MOST: i64 = 200;

const FACT: &str = "SELECT f.id, f.document_id, f.object_type, r._id, f.property, f.label, f.value, f.said, f.chunk_index, f.quote_start, f.quote_end, f.page, f.read_by, f.confidence,
       f.valid_from::text, f.valid_to::text, f.said_on::text, f.stands, f.state, f.decided_by, f.decided_at::text, f.found_at::text, COALESCE(NULLIF(d.title, ''), d.filename), d.kind, d.level, d.compartments,
       EXISTS (SELECT 1 FROM sepia.document_links l WHERE l.document_id = f.document_id AND l.object_type = f.object_type AND l.object_id IN (f.object_id, r._id)), f.run_id
  FROM sepia.facts f JOIN sepia.documents d ON d.id = f.document_id LEFT JOIN sepia.merges g ON g.object_type = f.object_type AND g.from_id = f.object_id";

/// What waits for someone to decide.
const TO_DECIDE: &str = "f.state = 'found' AND f.stands IN ('differs', 'new')";

fn no_such_fact() -> Refusal {
    Refusal::new("not_found", "There's nothing like that in a document you can read.", "Use `decisions` with kind `differs` or `new_values` to see what's waiting.")
}

fn no_way_to_set(property: &str) -> Refusal {
    Refusal::new(
        "no_action",
        format!("No action you may run sets {} from a document.", crate::drop::words(property)),
        "Change it in the system it comes from, and this goes away once Sepia has read it.",
    )
}

/// One value a document states, as it's kept, with the record it's about now.
#[derive(Clone)]
pub(crate) struct Kept {
    id: i64,
    document: String,
    ty: String,
    object: String,
    property: Option<String>,
    label: String,
    value: Value,
    said: String,
    at: Option<(i32, i32, i32)>,
    page: Option<i32>,
    by: String,
    sure: Option<f32>,
    from: Option<String>,
    to: Option<String>,
    on: Option<String>,
    stands: String,
    state: String,
    decided_by: Option<String>,
    decided_at: Option<String>,
    found_at: String,
    title: String,
    kind: Option<String>,
    level: i32,
    compartments: Vec<String>,
    filed: bool,
    run: Option<i64>,
}

impl Kept {
    fn from_row(r: &postgres::Row) -> Kept {
        let span: (Option<i32>, Option<i32>, Option<i32>) = (r.get(8), r.get(9), r.get(10));
        Kept {
            id: r.get(0),
            document: r.get(1),
            ty: r.get(2),
            object: r.get(3),
            property: r.get(4),
            label: r.get(5),
            value: r.get(6),
            said: r.get(7),
            at: match span {
                (Some(c), Some(s), Some(e)) => Some((c, s, e)),
                _ => None,
            },
            page: r.get(11),
            by: r.get(12),
            sure: r.get(13),
            from: r.get(14),
            to: r.get(15),
            on: r.get(16),
            stands: r.get(17),
            state: r.get(18),
            decided_by: r.get(19),
            decided_at: r.get(20),
            found_at: r.get(21),
            title: r.get(22),
            kind: r.get(23),
            level: r.get(24),
            compartments: r.get(25),
            filed: r.get(26),
            run: r.get(27),
        }
    }

    fn object(&self) -> String {
        format!("{}/{}", self.ty, self.object)
    }

    /// What the document says, with a text marked as someone's words.
    fn value(&self) -> Value {
        if self.value.is_string() && self.label_is_words() { untrusted(self.value.clone()) } else { self.value.clone() }
    }

    fn label_is_words(&self) -> bool {
        // A date is Sepia's own reading of what stands there. Every other text is the document's.
        !self.value.as_str().is_some_and(|s| s.len() == 10 && s.as_bytes().iter().enumerate().all(|(i, b)| if i == 4 || i == 7 { *b == b'-' } else { b.is_ascii_digit() }))
    }

    fn document_view(&self) -> Value {
        json!({ "id": self.document, "title": untrusted(json!(self.title)), "kind": self.kind })
    }

    fn need(&self) -> sepia_ontology::check::Need {
        sepia_ontology::check::Need { level: self.level.max(0) as usize, compartments: self.compartments.iter().cloned().collect() }
    }
}

/// The input of an action that sets a property to what's given, if running the action needs nothing else said. One that
/// numbers, freezes or files the record, or has a page of its own, is more than setting a value.
fn sets(action: &Action, property: &str) -> Option<String> {
    if action.target == "none" || action.freeze.is_some() || action.sequence.is_some() || action.render.is_some() || action.public.is_some() {
        return None;
    }
    if action.effects.iter().any(|e| matches!(e, Effect::Delete(_) | Effect::Create { .. })) {
        return None;
    }
    let param = action.effects.iter().find_map(|e| match e {
        Effect::Set(set) => set.get(property).and_then(|from| input_of(from, property)).map(str::to_string),
        _ => None,
    })?;
    let alone = action.params.iter().all(|(name, p)| *name == param || !p.required);
    (alone && action.params.contains_key(&param)).then_some(param)
}

/// The other systems an action writes to, by name.
fn writes_to(action: &Action) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for effect in &action.effects {
        if let Effect::Call { system, .. } = effect
            && !out.contains(system)
        {
            out.push(system.clone());
        }
    }
    out
}

impl<'a> Engine<'a> {
    /// What documents say of records of one type, as `only` narrows it, oldest first: of documents, records and
    /// properties the reader may read, and nothing else.
    fn facts_of(&mut self, call: &mut Call<'_>, ty: &str, only: &str, most: i64) -> Result<Vec<Kept>, Refusal> {
        let Some(t) = self.object_type(ty) else { return Ok(Vec::new()) };
        if !self.can_read_type(call.actor, ty) {
            return Ok(Vec::new());
        }
        let names: Vec<String> = t.properties.keys().filter(|p| call.actor.clearance.covers(&self.checker.member_need(ty, p))).map(|p| text(p)).collect();
        let seen = self.documents_seen(call)?;
        let sql = format!(
            "{FACT} JOIN {} r ON r._id = COALESCE(g.into_id, f.object_id) AND r._level <= {}
             WHERE f.object_type = {} AND (f.property IS NULL OR f.property = ANY(ARRAY[{}]::text[])) AND {seen} AND {only} ORDER BY f.found_at, f.id LIMIT {most}",
            table(ty),
            call.actor.clearance.level,
            text(ty),
            names.join(", "),
        );
        Ok(self.rows(&sql, &[])?.iter().map(Kept::from_row).collect())
    }

    /// Some of what documents say by id, those the reader may read.
    fn facts_by_id(&mut self, call: &mut Call<'_>, ids: &[i64], lock: bool) -> Result<Vec<Kept>, Refusal> {
        let types = self.rows(&format!("SELECT object_type FROM sepia.facts WHERE id = ANY($1){}", if lock { " FOR UPDATE" } else { "" }), &[&ids])?;
        let types: BTreeSet<String> = types.iter().map(|r| r.get(0)).collect();
        let wanted = ids.iter().map(i64::to_string).collect::<Vec<_>>().join(", ");
        let mut out = Vec::new();
        for ty in types {
            out.extend(self.facts_of(call, &ty, &format!("f.id = ANY(ARRAY[{wanted}]::bigint[])"), MOST)?);
        }
        Ok(out)
    }

    /// The actions the actor may run on a type that set a property from one input and need nothing else, each with that
    /// input, in the model's order.
    fn setters(&self, call: &Call<'_>, ty: &str, property: &str) -> Vec<(String, String)> {
        let Some(t) = self.object_type(ty) else { return Vec::new() };
        t.actions
            .iter()
            .filter(|(name, _)| call.actor.clearance.covers(&self.run_need(ty, name)))
            .filter_map(|(name, action)| sets(action, property).map(|param| (name.clone(), param)))
            .filter(|(name, param)| call.actor.clearance.covers(&self.param_need(ty, name, param)))
            .collect()
    }

    /// Whether any action in the model sets a property, whoever may run it.
    fn is_ever_set(&self, ty: &str, property: &str) -> bool {
        self.object_type(ty).is_some_and(|t| t.actions.values().any(|a| sets(a, property).is_some()))
    }

    /// What a record holds of one property now, the system it's from, and since when.
    fn holds(&mut self, call: &mut Call<'_>, ty: &str, id: &str, property: &str) -> Result<Value, Refusal> {
        let object = format!("{ty}/{id}");
        let column = self.column(call, ty, "r", property, property, true)?;
        let values = self.select_one(call, ty, id, &object, &[column])?;
        let row = self.rows(
            &format!(
                "SELECT COALESCE(split_part(r._sources ->> $2, ':', 1), r._source),
                        (SELECT CASE WHEN count(*) > 1 THEN max({HAPPENED})::date::text END FROM sepia.history h LEFT JOIN sepia.syncs s ON s.id = h.sync_id WHERE h.object_type = $3 AND h.object_id = r._id AND h.property = $2),
                        EXISTS (SELECT 1 FROM sepia.history h WHERE h.object_type = $3 AND h.object_id = r._id AND h.property = '_level')
                 FROM {} r WHERE r._id = $1",
                table(ty)
            ),
            &[&id, &property, &ty],
        )?;
        let (system, since, moved): (Option<String>, Option<String>, bool) = row.first().map(|r| (r.get(0), r.get(1), r.get(2))).unwrap_or((None, None, false));
        // A value that's never changed was there when Sepia first read it, which isn't since when it holds. A record whose
        // level has moved may have changed while it was above the reader. Neither says when.
        Ok(json!({ "value": values.get(property).cloned().unwrap_or(Value::Null), "system": system.filter(|s| !s.is_empty()), "since": since.filter(|_| !moved) }))
    }

    /// One value a document states, as a list shows it.
    fn fact_view(&self, call: &Call<'_>, f: &Kept) -> Value {
        let mut out = json!({
            "id": f.id,
            "object": f.object(),
            "type": f.ty,
            "label": f.property.is_none().then(|| untrusted(json!(f.label))),
            "property": f.property,
            "value": f.value(),
            "said": untrusted(json!(f.said)),
            "page": f.page,
            "stands": f.stands,
            "state": f.state,
            "document": f.document_view(),
        });
        if let Some(property) = &f.property {
            let p = self.object_type(&f.ty).and_then(|t| t.properties.get(property));
            out["unit"] = json!(p.and_then(|p| p.unit.clone()));
            out["can_use"] = json!(!self.setters(call, &f.ty, property).is_empty());
        }
        out
    }

    /// What one document says, or what it says of one record.
    pub(super) fn document_says(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        let given = string_arg(args, "document")?;
        let id = given.strip_prefix("Document/").unwrap_or(given).to_string();
        self.one_document(call, &id)?;
        let of = match optional_string(args, "object") {
            Some(object) => {
                let (ty, record) = self.visible(call, object)?;
                Some((ty.to_string(), record))
            }
            None => None,
        };
        let types: Vec<String> = match &of {
            Some((ty, _)) => vec![ty.clone()],
            None => self.rows("SELECT DISTINCT object_type FROM sepia.facts WHERE document_id = $1 ORDER BY 1", &[&id])?.iter().map(|r| r.get(0)).collect(),
        };
        let mut found = Vec::new();
        for ty in types {
            let mut only = format!("f.document_id = {} AND f.property IS NOT NULL AND f.state <> 'rejected'", text(&id));
            if let Some((_, record)) = &of {
                only.push_str(&format!(" AND r._id = {}", text(record)));
            }
            found.extend(self.facts_of(call, &ty, &only, MOST)?);
        }
        found.sort_by_key(|f| (f.page, f.id));
        let mut titles: BTreeMap<String, Value> = BTreeMap::new();
        let mut says = Vec::new();
        for f in &found {
            let object = f.object();
            if !titles.contains_key(&object) {
                let title = self.title_of(call, &f.ty, &f.object)?;
                titles.insert(object.clone(), title);
                call.records.push(object.clone());
            }
            let mut view = self.fact_view(call, f);
            view["title"] = titles[&object].clone();
            if f.stands == "differs"
                && let Some(property) = &f.property
            {
                view["holds"] = self.holds(call, &f.ty, &f.object, property)?;
            }
            says.push(view);
        }
        call.records.push(format!("Document/{id}"));
        Ok(json!({ "document": format!("Document/{id}"), "says": says }))
    }

    /// One value a document states beside what its record holds, where it stands in the document, and what using it
    /// would do.
    pub(super) fn fact(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        let id = args.get("id").and_then(Value::as_i64).ok_or_else(|| Refusal::new("missing_argument", "Say which value, with `id`.", "Give its number, from `decisions`."))?;
        let f = self.facts_by_id(call, &[id], false)?.pop().ok_or_else(no_such_fact)?;
        let property = f.property.clone().ok_or_else(no_such_fact)?;
        let object = f.object();
        let title = self.title_of(call, &f.ty, &f.object)?;
        let holds = self.holds(call, &f.ty, &f.object, &property)?;
        let mut out = self.fact_view(call, &f);
        out["title"] = title;
        out["holds"] = holds;
        out["filed"] = json!(f.filed);
        out["valid_from"] = json!(f.from);
        out["valid_to"] = json!(f.to);
        out["said_on"] = json!(f.on);
        out["read_by"] = if f.by == "sepia" { json!({ "kind": "rule" }) } else { json!({ "kind": "model", "model": f.by, "confidence": f.sure }) };
        if let Some((chunk, start, end)) = f.at {
            let words = self.rows("SELECT text FROM sepia.document_chunks WHERE document_id = $1 AND chunk_index = $2", &[&f.document, &chunk])?;
            if let Some(passage) = self.passage_for(call, &f.document, chunk, Some((start, end)), None)? {
                out["passage"] = passage;
                out["passage"]["text"] = untrusted(json!(words.first().map(|r| r.get::<_, String>(0)).unwrap_or_default()));
            }
        }
        if let Some((action, _)) = self.setters(call, &f.ty, &property).into_iter().next() {
            let a = &self.compiled.ontology.object_types[&f.ty].actions[&action];
            // Anyone who may read the property reads it once it's there, whoever may read the document.
            let wider = !self.checker.member_need(&f.ty, &property).covers(&f.need());
            out["use"] = json!({ "action": action, "writes_to": writes_to(a), "wider": wider });
        }
        if f.state != "found" {
            out["decided"] = json!({ "by": f.decided_by, "at": f.decided_at, "run": f.run });
        }
        out["you_can_decide"] = json!(matches!(f.state.as_str(), "found" | "kept") && matches!(f.stands.as_str(), "differs" | "new") && call.actor.kind == "person" && call.actor.via.is_none());
        call.records.push(object);
        call.records.push(format!("Document/{}", f.document));
        Ok(out)
    }

    /// Decides what a document says of a record: use it, keep what the record holds, or say it isn't about the record.
    pub(super) fn decide_facts(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        if call.actor.kind != "person" || call.actor.via.is_some() {
            return Err(Refusal::new("people_only", "Only a person decides between a document and a record.", "Tell the person you work for. It's in their Decisions."));
        }
        let ids: Vec<i64> = args.get("ids").and_then(Value::as_array).map(|l| l.iter().filter_map(Value::as_i64).collect()).unwrap_or_default();
        let keep: Vec<i64> = args.get("keep").and_then(Value::as_array).map(|l| l.iter().filter_map(Value::as_i64).collect()).unwrap_or_default();
        if ids.is_empty() || (ids.len() + keep.len()) as i64 > MOST {
            return Err(Refusal::new("missing_argument", format!("Say which values, with `ids`, at most {MOST}."), "Give their numbers, from `decisions`."));
        }
        let decision = string_arg(args, "decision")?;
        if !keep.is_empty() && decision != "use" {
            return Err(Refusal::new("bad_decision", "`keep` is only used together with `use`.", "Use `decision: \"use\"` when keeping the rest in the same call."));
        }
        let all_ids: Vec<i64> = ids.iter().chain(&keep).copied().collect();
        let all = self.facts_by_id(call, &all_ids, true)?;
        let wanted: BTreeSet<i64> = all_ids.iter().copied().collect();
        if all.len() != wanted.len() {
            return Err(no_such_fact());
        }
        if let Some(f) = all.iter().find(|f| f.document != all[0].document || f.object() != all[0].object()) {
            return Err(Refusal::new("one_at_a_time", format!("These are about more than one record or document, such as {}.", f.object()), "Decide what one document says of one record at a time."));
        }
        let use_set: BTreeSet<i64> = ids.iter().copied().collect();
        let (facts, kept): (Vec<Kept>, Vec<Kept>) = all.into_iter().partition(|f| use_set.contains(&f.id));
        if facts.iter().any(|f| !(f.state == "found" || (f.state == "kept" && decision == "use"))) || kept.iter().any(|f| f.state != "found") {
            return Err(Refusal::new("already_decided", "This has been decided already.", "Open it to see who decided it."));
        }
        let (by, first) = (call.actor.id.clone(), facts[0].clone());
        call.records.push(first.object());
        call.records.push(format!("Document/{}", first.document));
        match decision {
            "keep" => {
                self.rows("UPDATE sepia.facts SET state = 'kept', decided_by = $2, decided_at = now() WHERE id = ANY($1) RETURNING 1", &[&ids, &by])?;
                Ok(json!({ "ids": ids, "state": "kept" }))
            }
            "not_about" => {
                // A document that only names the record didn't mean it, so nothing it says is about it. One that's filed
                // on the record is, and only this value isn't.
                if first.filed {
                    self.rows("UPDATE sepia.facts SET state = 'rejected', decided_by = $2, decided_at = now() WHERE id = ANY($1) RETURNING 1", &[&ids, &by])?;
                } else {
                    self.decide_mention(call, &json!({ "document": first.document, "object": first.object(), "right": false }))?;
                    self.client.execute(
                        "DELETE FROM sepia.facts f WHERE f.document_id = $1 AND f.object_type = $2 AND f.state = 'found'
                           AND (f.object_id = $3 OR f.object_id IN (SELECT from_id FROM sepia.merges WHERE object_type = $2 AND into_id = $3))",
                        &[&first.document, &first.ty, &first.object],
                    )?;
                }
                Ok(json!({ "ids": ids, "state": "rejected" }))
            }
            "use" => {
                let mut res = self.use_facts(call, facts)?;
                if !keep.is_empty() {
                    self.rows("UPDATE sepia.facts SET state = 'kept', decided_by = $2, decided_at = now() WHERE id = ANY($1) AND state = 'found' RETURNING 1", &[&keep, &by])?;
                    res["kept"] = json!(keep);
                }
                Ok(res)
            }
            other => Err(Refusal::new("bad_decision", format!("`{other}` isn't a way to decide this."), "Use use, keep or not_about.")),
        }
    }

    /// Runs the actions that put what a document says on its record: as few as set all of it.
    fn use_facts(&mut self, call: &mut Call<'_>, mut left: Vec<Kept>) -> Result<Value, Refusal> {
        let (first, by) = (left[0].clone(), call.actor.id.clone());
        let mut runs = Vec::new();
        while !left.is_empty() {
            // The action that sets the most of what's left, the model's first when several do.
            let mut best: Option<(String, Vec<(i64, String)>)> = None;
            for f in &left {
                let property = f.property.as_deref().ok_or_else(no_such_fact)?;
                let setters = self.setters(call, &f.ty, property);
                if setters.is_empty() {
                    return Err(no_way_to_set(property));
                }
                for (action, _) in setters {
                    let covers: Vec<(i64, String)> = left
                        .iter()
                        .filter_map(|o| self.setters(call, &o.ty, o.property.as_deref()?).into_iter().find(|(name, _)| *name == action).map(|(_, param)| (o.id, param)))
                        .collect();
                    if best.as_ref().is_none_or(|(_, most)| covers.len() > most.len()) {
                        best = Some((action, covers));
                    }
                }
            }
            let (action, covers) = best.ok_or_else(no_such_fact)?;
            let (now, rest): (Vec<Kept>, Vec<Kept>) = left.into_iter().partition(|f| covers.iter().any(|(id, _)| *id == f.id));
            left = rest;
            runs.push(self.use_with(call, &action, &now, &covers)?);
        }
        let state = if runs.iter().all(|r| r["state"] == "done") { "done" } else { "waiting" };
        Ok(json!({ "object": first.object(), "by": by, "state": state, "runs": runs }))
    }

    fn use_with(&mut self, call: &mut Call<'_>, action: &str, facts: &[Kept], covers: &[(i64, String)]) -> Result<Value, Refusal> {
        let first = &facts[0];
        let (mut params, mut quotes) = (Map::new(), Vec::new());
        for f in facts {
            let param = covers.iter().find(|(id, _)| *id == f.id).map(|(_, p)| p.clone()).ok_or_else(no_such_fact)?;
            if let Some((chunk, start, end)) = f.at {
                let model = f.by != "sepia";
                quotes.push(Quote {
                    param: param.clone(),
                    document: f.document.clone(),
                    chunk,
                    start,
                    end,
                    by_kind: if model { "model" } else { "rule" }.to_string(),
                    by: "Sepia".to_string(),
                    model: model.then(|| f.by.clone()),
                    confidence: f.sure,
                    read_value: None,
                });
            }
            params.insert(param, f.value.clone());
        }
        let mut ids: Vec<i64> = facts.iter().map(|f| f.id).collect();
        ids.sort_unstable();
        let key = format!("facts:{}", ids.iter().map(i64::to_string).collect::<Vec<_>>().join(","));
        let before: i64 = self.rows("SELECT count(*) FROM sepia.runs WHERE run_key LIKE $1 || ':%'", &[&key])?[0].get(0);
        let asked = json!({ "reason": format!("Read from {}.", first.title), "key": format!("{key}:{before}") });
        self.accepted = Some(quotes);
        let ran = self.start_run(call, &first.ty, Some(&first.object), action, Some(&Value::Object(params)), &asked, None);
        self.accepted = None;
        let ran = ran?;
        // While it waits, whoever may approve it reads its values, so they have to be cleared for the document too.
        if ran["state"] == "waiting" && !self.run_need(&first.ty, action).covers(&first.need()) {
            return Err(Refusal::new(
                "cant_wait",
                "Someone else has to approve this, and some of those who may aren't cleared for the document.",
                "Ask someone who may approve it alone, or change the value on the record yourself.",
            ));
        }
        let run = ran["run"].as_i64();
        self.rows("UPDATE sepia.facts SET state = 'accepted', decided_by = $2, decided_at = now(), run_id = $3 WHERE id = ANY($1) RETURNING 1", &[&ids, &call.actor.id, &run])?;
        Ok(json!({ "run": run, "action": action, "state": ran["state"] }))
    }

    /// Whether a value a document gives waits on the reader in Decisions. One some action sets is for whoever may run one.
    /// One nothing sets is for whoever may read it when it differs, since it has to be put right in its own system, and
    /// for nobody when the record only lacks it.
    fn waits_on(&self, call: &Call<'_>, ty: &str, property: &str, stands: &str) -> bool {
        !self.setters(call, ty, property).is_empty() || (stands == "differs" && !self.is_ever_set(ty, property))
    }

    /// What documents say of a record's values that the record doesn't, by property.
    pub(super) fn said_of_values(&mut self, call: &mut Call<'_>, ty: &str, id: &str) -> Result<HashMap<String, Value>, Refusal> {
        let found = self.facts_of(call, ty, &format!("r._id = {} AND {TO_DECIDE}", text(id)), MOST)?;
        let mut out = HashMap::new();
        for f in &found {
            if let Some(property) = f.property.clone() {
                let waits = self.waits_on(call, ty, &property, &f.stands);
                out.insert(property, json!({ "id": f.id, "value": f.value(), "stands": f.stands, "waits": waits, "page": f.page, "document": f.document_view() }));
            }
        }
        Ok(out)
    }

    /// What waits on the reader in Decisions, oldest first: each value that differs from its record's, and the values a
    /// document gives a record that has none, together.
    pub(crate) fn facts_waiting(&mut self, call: &mut Call<'_>, stands: &str, most: i64) -> Result<(Vec<(String, Value)>, bool), Refusal> {
        let kinds: Vec<(String, String)> = self
            .rows(&format!("SELECT DISTINCT f.object_type, f.property FROM sepia.facts f WHERE {TO_DECIDE} AND f.stands = $1 AND f.property IS NOT NULL ORDER BY 1, 2"), &[&stands])?
            .iter()
            .map(|r| (r.get(0), r.get(1)))
            .collect();
        let mut by_type: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for (ty, property) in kinds {
            if self.waits_on(call, &ty, &property, stands) {
                by_type.entry(ty).or_default().push(text(&property));
            }
        }
        let mut found = Vec::new();
        let mut more = false;
        for (ty, properties) in by_type {
            let mut some = self.facts_of(call, &ty, &format!("{TO_DECIDE} AND f.stands = {} AND f.property = ANY(ARRAY[{}]::text[])", text(stands), properties.join(", ")), most + 1)?;
            more |= some.len() as i64 > most;
            some.truncate(most as usize);
            found.extend(some);
        }
        let mut out: Vec<(String, Value)> = Vec::new();
        if stands == "differs" {
            for f in &found {
                let property = f.property.clone().unwrap_or_default();
                let holds = self.holds(call, &f.ty, &f.object, &property)?;
                let title = self.title_of(call, &f.ty, &f.object)?;
                let unit = self.object_type(&f.ty).and_then(|t| t.properties.get(&property)).and_then(|p| p.unit.clone());
                out.push((
                    f.found_at.clone(),
                    json!({
                        "key": format!("fact:{}", f.id),
                        "kind": "differs",
                        "title": crate::drop::words(&property),
                        "object": f.object(),
                        "record": title,
                        "document": f.document_view(),
                        "property": property,
                        "unit": unit,
                        "says": f.value(),
                        "holds": holds["value"],
                        "from": { "kind": "sepia" },
                        "opens": { "fact": f.id },
                    }),
                ));
            }
            return Ok((out, more));
        }
        let mut together: Vec<(String, String, String, i64)> = Vec::new();
        for f in &found {
            match together.iter_mut().find(|(d, o, _, _)| *d == f.document && *o == f.object()) {
                Some(g) => g.3 += 1,
                None => together.push((f.document.clone(), f.object(), f.found_at.clone(), 1)),
            }
        }
        for (document, object, since, count) in together {
            let f = found.iter().find(|f| f.document == document && f.object() == object).expect("made from these");
            let title = self.title_of(call, &f.ty, &f.object)?;
            out.push((
                since,
                json!({
                    "key": format!("facts:{document}:{object}"),
                    "kind": "new_values",
                    "title": format!("{count} new {}", if count == 1 { "value" } else { "values" }),
                    "object": object,
                    "record": title,
                    "document": f.document_view(),
                    "count": count,
                    "from": { "kind": "sepia" },
                    "opens": { "document": document, "about": object },
                }),
            ));
        }
        Ok((out, more))
    }
}

/// The tools this answers, as the toolkit lists and runs them (see `crate::tools::Tool`).
pub(crate) const TOOLS: &[Tool] = &[
    Tool::unlisted("document_says", |e, c, a| e.document_says(c, a)),
    Tool::unlisted("fact", |e, c, a| e.fact(c, a)),
    Tool::unlisted("decide_facts", |e, c, a| e.decide_facts(c, a)),
];
