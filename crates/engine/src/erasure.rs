//! Erasing a person under the GDPR, keeping what GoBD retains.
//!
//! A person asks to be forgotten. Someone cleared for the highest level and every compartment opens the record that is
//! them, such as a client, and sees everything erasing it touches (`erasure_preview`): the records that belong to it,
//! with the properties the model marks `personal` and every version of them in the history, to be blanked; their notes,
//! attachments and search entries, to be deleted; and the records frozen under GoBD (`sepia.frozen_records`), to be
//! kept as they are with their documents until their retention ends, eight years after the end of the year each was
//! finalized (§ 147 AO). Asking for approval (`start_erasure`) puts it in Decisions, where another person cleared for
//! everything approves it (`decide_erasure`), never the one who asked. Approved, it runs in the call's one
//! transaction, and a certificate goes on the audit log: what was erased, by count and address, never the values. The
//! audit log itself is never changed. Once the last kept record's retention ends, Decisions offers to erase those too.
//!
//! Anyone else never sees any of it: every tool here refuses them in the same words as a record that isn't there.
//!
//! Which records belong to the one erased is worked out from the model's links alone, so nothing here knows a
//! business: the records with a `one` link to it (a client's contacts, interactions and invoices), the record that's
//! the same thing in another form through a one-to-one link (the lead a client came from), theirs in turn, and the
//! email threads with their address. The values of a record a source fills are listed, not changed: the source holds
//! them and would bring them back on the next sync. Once the source has dropped it, they're blanked like any other.
//!
//! What else Sepia keeps about any of them goes with it (`erased_words.rs`): email, conversations with Ask and agents,
//! signals, tasks, what runs were given and sent, and their name wherever somebody wrote it.

use crate::tools::Tool;
use crate::engine::{Call, Engine, Refusal};
use crate::erased_words::Known;
use crate::tools::{optional_string, string_arg};
use sepia_schema::{columns_of, ident, table};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

/// How many links away from the record erasing it reaches, at most.
const DEEPEST: usize = 6;

/// How many records one erasure may touch. Past it, the erasure is refused, since it's reaching far beyond a person.
const MOST_RECORDS: usize = 5000;

/// How a person may ask to be forgotten.
pub const ASKED_HOW: [&str; 4] = ["email", "letter", "in_person", "form"];

/// How many of a type's records the preview names by title. The rest are counted.
const NAMED: usize = 5;

/// A record found while working out what an erasure touches.
pub(crate) type Address = (String, String);

/// What erasing a record touches, worked out from the store as it is now.
struct Plan {
    /// Records with personal values to blank, by type: each record's id, and the ids merged into it, whose history
    /// is its own.
    blank: BTreeMap<String, Vec<String>>,
    merged: BTreeMap<String, Vec<String>>,
    /// Records frozen under GoBD, kept as they are: their address, number, the day they were finalized, when their
    /// retention ends, and their document.
    kept: Vec<Kept>,
    /// Records a source still fills, whose values Sepia doesn't change.
    elsewhere: Vec<(Address, String)>,
    /// What the person is known by.
    known: Known,
}

struct Kept {
    address: Address,
    number: Option<String>,
    finalized_on: String,
    until: String,
}

impl Plan {
    fn blank_addresses(&self) -> Vec<Address> {
        self.blank.iter().flat_map(|(ty, ids)| ids.iter().map(move |id| (ty.clone(), id.clone()))).collect()
    }

    /// Every record what Sepia keeps may be about: the blanked ones, those merged into them, and those a source fills.
    fn about(&self) -> Vec<Address> {
        let merged = self.merged.iter().flat_map(|(ty, ids)| ids.iter().map(move |id| (ty.clone(), id.clone())));
        self.blank_addresses().into_iter().chain(merged).chain(self.elsewhere.iter().map(|(a, _)| a.clone())).collect()
    }

    /// Every id the blanked records' history and notes may be under: their own, and those merged into them.
    fn all_ids(&self, ty: &str) -> Vec<String> {
        let mut ids = self.blank.get(ty).cloned().unwrap_or_default();
        ids.extend(self.merged.get(ty).cloned().unwrap_or_default());
        ids
    }
}

/// Splits a list of addresses into the two arrays `unnest` takes.
fn columns(addresses: &[Address]) -> (Vec<String>, Vec<String>) {
    addresses.iter().cloned().unzip()
}

fn objects(addresses: &[Address]) -> Vec<String> {
    addresses.iter().map(|(t, i)| format!("{t}/{i}")).collect()
}

fn no_such_request() -> Refusal {
    Refusal::new("not_found", "There's no such erasure request, or you can't see it.", "Open the record's dossier, or look in Decisions.")
}

impl<'a> Engine<'a> {
    /// Only a person, as themselves, cleared for the highest level and every compartment, may see or do anything here.
    /// Anyone else is told what they'd be told about a record that isn't there.
    fn eraser(&self, call: &Call<'_>) -> Result<(), Refusal> {
        if call.actor.kind == "person" && call.actor.via.is_none() && crate::manager::may_manage(self, call.actor) {
            return Ok(());
        }
        Err(Refusal::not_found())
    }

    /// The properties that hold a person's data: the ones the model marks, and an email thread's subject and who it's
    /// with, whether or not it marks them.
    pub(crate) fn personal(&self, ty: &str) -> Vec<String> {
        let thread = sepia_schema::apps::is_a_thread(&self.compiled.ontology, ty);
        let is = |name: &str| thread && matches!(name, "subject" | "correspondent");
        self.object_type(ty).map(|t| t.properties.iter().filter(|(n, p)| p.personal || is(n)).map(|(n, _)| n.clone()).collect()).unwrap_or_default()
    }

    /// The records that belong to `start`, and `start` itself, as far as `DEEPEST` links away.
    fn reach(&mut self, start: &Address) -> Result<Vec<Address>, Refusal> {
        let compiled = self.compiled;
        let ontology = &compiled.ontology;
        let mut seen: BTreeSet<Address> = BTreeSet::from([start.clone()]);
        let mut order = vec![start.clone()];
        let mut frontier = vec![start.clone()];
        for _ in 0..DEEPEST {
            let mut by_type: BTreeMap<&str, Vec<String>> = BTreeMap::new();
            for (ty, id) in &frontier {
                by_type.entry(ty.as_str()).or_default().push(id.clone());
            }
            let mut found: Vec<Address> = Vec::new();
            for (ty, ids) in by_type {
                // Records with a `one` link to these: what belongs to them.
                for (owner, t) in &ontology.object_types {
                    for (name, l) in &t.links {
                        if l.to != ty || l.cardinality != "one" {
                            continue;
                        }
                        let rows = self.rows("SELECT from_id FROM sepia.links WHERE from_type = $1 AND link = $2 AND to_type = $3 AND to_id = ANY($4)", &[owner, name, &ty, &ids])?;
                        found.extend(rows.iter().map(|r| (owner.clone(), r.get::<_, String>(0))));
                    }
                }
                // The same thing in another form: a one-to-one link from these.
                if let Some(t) = ontology.object_types.get(ty) {
                    for (name, l) in &t.links {
                        if l.cardinality != "one" || l.inverse_cardinality != "one" || !ontology.object_types.contains_key(&l.to) {
                            continue;
                        }
                        let rows = self.rows("SELECT to_id FROM sepia.links WHERE from_type = $1 AND link = $2 AND from_id = ANY($3)", &[&ty, name, &ids])?;
                        found.extend(rows.iter().map(|r| (l.to.clone(), r.get::<_, String>(0))));
                    }
                }
            }
            frontier = found.into_iter().filter(|a| seen.insert(a.clone())).collect();
            order.extend(frontier.iter().cloned());
            if order.len() > MOST_RECORDS {
                return Err(Refusal::new(
                    "too_many",
                    format!("Erasing this reaches more than {MOST_RECORDS} records, far more than one person's."),
                    "Erase from the record that is the person, such as their contact or lead, rather than a firm with many people.",
                ));
            }
            if frontier.is_empty() {
                break;
            }
        }
        Ok(order)
    }

    /// Works out what erasing `start` touches now.
    fn plan(&mut self, start: &Address) -> Result<Plan, Refusal> {
        let mut reached = self.reach(start)?;
        let known = self.known_by(start, &reached)?;
        let there: BTreeSet<Address> = reached.iter().cloned().collect();
        reached.extend(self.threads_with(&known.emails)?.into_iter().filter(|a| !there.contains(a)));
        let (types, ids) = columns(&reached);
        let frozen = self.rows(
            "SELECT f.object_type, f.object_id, f.part_of_type, f.number, f.frozen_at::date::text, make_date(extract(year FROM f.frozen_at)::int + 8, 12, 31)::text
             FROM sepia.frozen_records f JOIN unnest($1::text[], $2::text[]) AS r (t, i) ON f.object_type = r.t AND f.object_id = r.i
             ORDER BY f.frozen_at, f.object_id",
            &[&types, &ids],
        )?;
        let frozen_at: BTreeSet<Address> = frozen.iter().map(|r| (r.get(0), r.get(1))).collect();
        let kept = frozen
            .iter()
            .filter(|r| r.get::<_, Option<String>>(2).is_none())
            .map(|r| Kept { address: (r.get(0), r.get(1)), number: r.get(3), finalized_on: r.get(4), until: r.get(5) })
            .collect();
        let mut plan = Plan { blank: BTreeMap::new(), merged: BTreeMap::new(), kept, elsewhere: Vec::new(), known };
        for (ty, id) in reached {
            if frozen_at.contains(&(ty.clone(), id.clone())) || self.personal(&ty).is_empty() {
                continue;
            }
            if !self.owned.contains(&ty) {
                let row = self.rows(&format!("SELECT _source, _source_missing FROM {} WHERE _id = $1", table(&ty)), &[&id])?;
                let (source, missing): (Option<String>, bool) = row.first().map(|r| (r.get(0), r.get(1))).unwrap_or((None, true));
                if !missing {
                    plan.elsewhere.push(((ty, id), source.unwrap_or_default()));
                    continue;
                }
            }
            plan.blank.entry(ty).or_default().push(id);
        }
        for (ty, ids) in &plan.blank {
            let merged = self.rows("SELECT from_id FROM sepia.merges WHERE object_type = $1 AND into_id = ANY($2)", &[ty, ids])?;
            if !merged.is_empty() {
                plan.merged.insert(ty.clone(), merged.iter().map(|r| r.get(0)).collect());
            }
        }
        Ok(plan)
    }

    /// The titles of some records of one type, as their dossiers head them.
    fn erasure_titles(&mut self, ty: &str, ids: &[String]) -> Result<Vec<Value>, Refusal> {
        let Some(t) = self.object_type(ty) else { return Ok(Vec::new()) };
        if !t.properties.contains_key(&t.title) || t.properties[&t.title].ty == "money" {
            return Ok(ids.iter().map(|i| json!(i)).collect());
        }
        let rows = self.rows(&format!("SELECT _id, ({})::text FROM {} WHERE _id = ANY($1) ORDER BY _id", ident(&t.title), table(ty)), &[&ids])?;
        Ok(rows.iter().map(|r| json!({ "object": format!("{ty}/{}", r.get::<_, String>(0)), "title": r.get::<_, Option<String>>(1) })).collect())
    }

    /// Counts everything the plan touches, as the preview and the decision show it. Only an eraser reads this, cleared
    /// for everything, so it hides nothing and names records by their titles.
    fn describe(&mut self, plan: &Plan) -> Result<Value, Refusal> {
        let mut blank = Vec::new();
        let (mut records, mut versions) = (0, 0i64);
        for (ty, ids) in plan.blank.clone() {
            let fields = self.personal(&ty);
            let all = plan.all_ids(&ty);
            let counted: i64 = self
                .rows(
                    "SELECT count(*) FROM sepia.history WHERE object_type = $1 AND object_id = ANY($2) AND property = ANY($3) AND (old_value IS NOT NULL OR new_value IS NOT NULL)",
                    &[&ty, &all, &fields],
                )?
                .first()
                .map(|r| r.get(0))
                .unwrap_or(0);
            let named = self.erasure_titles(&ty, &ids.iter().take(NAMED).cloned().collect::<Vec<_>>())?;
            records += ids.len();
            versions += counted;
            blank.push(json!({ "type": ty, "records": ids.len(), "named": named, "fields": fields, "versions": counted }));
        }
        let (types, ids) = columns(&plan.blank_addresses());
        let (about, about_ids) = columns(&plan.about());
        let notes = self.notes_on(plan)?;
        let files = self.rows(
            "SELECT d.id, d.filename, d.byte_size, EXISTS (SELECT 1 FROM sepia.filings f WHERE f.document_id = d.id AND f.state = 'filed')
             FROM sepia.documents d
             WHERE d.id IN (SELECT l.document_id FROM sepia.document_links l JOIN unnest($1::text[], $2::text[]) AS r (t, i) ON l.object_type = r.t AND l.object_id = r.i)
               AND d.id NOT IN (SELECT document_id FROM sepia.frozen_records WHERE document_id IS NOT NULL)
             ORDER BY d.created_at, d.id",
            &[&about, &about_ids],
        )?;
        // Other files that say who they are stay, and are listed for whoever decides to look at.
        let named_in = self.rows(
            "SELECT DISTINCT d.id, COALESCE(NULLIF(d.title, ''), d.filename) FROM sepia.document_mentions m JOIN unnest($1::text[], $2::text[]) AS r (t, i) ON m.object_type = r.t AND m.object_id = r.i
             JOIN sepia.documents d ON d.id = m.document_id
             WHERE m.state <> 'rejected' AND d.id <> ALL($3) AND d.id NOT IN (SELECT document_id FROM sepia.frozen_records WHERE document_id IS NOT NULL) ORDER BY 2, 1",
            &[&about, &about_ids, &files.iter().map(|r| r.get(0)).collect::<Vec<String>>()],
        )?;
        let on = plan.about();
        let runs = self.runs_on(&on)?;
        let mut words = self.clear_words(&on, &runs, &plan.known, false)?.view();
        words["runs"] = json!(runs.len());
        let bytes: i64 = files.iter().map(|r| r.get::<_, i64>(2)).sum();
        let filed = files.iter().filter(|r| r.get::<_, bool>(3)).count();
        let search: i64 = self
            .rows("SELECT count(*) FROM sepia.search s JOIN unnest($1::text[], $2::text[]) AS r (t, i) ON s.object_type = r.t AND s.object_id = r.i", &[&types, &ids])?
            .first()
            .map(|r| r.get(0))
            .unwrap_or(0);
        let mut kept = Vec::new();
        for k in &plan.kept {
            kept.push(json!({ "object": format!("{}/{}", k.address.0, k.address.1), "type": k.address.0, "number": k.number, "finalized_on": k.finalized_on, "until": k.until }));
        }
        let kept_until = plan.kept.iter().map(|k| k.until.clone()).max();
        let elsewhere: Vec<Value> = plan.elsewhere.iter().map(|((t, i), s)| json!({ "object": format!("{t}/{i}"), "type": t, "system": s })).collect();
        Ok(json!({
            "blank": blank,
            "blank_total": { "records": records, "versions": versions },
            "delete": {
                "notes": notes.len(),
                "attachments": files.iter().map(|r| json!({ "document": r.get::<_, String>(0), "filename": r.get::<_, String>(1), "bytes": r.get::<_, i64>(2) })).collect::<Vec<_>>(),
                "attachment_bytes": bytes,
                "filed_copies": filed,
                "search_entries": search,
                "words": words,
            },
            "named_in": named_in.iter().map(|r| json!({ "document": r.get::<_, String>(0), "title": r.get::<_, String>(1) })).collect::<Vec<_>>(),
            "kept": kept,
            "kept_until": kept_until,
            "elsewhere": elsewhere,
        }))
    }

    /// The notes on the records, by id.
    fn notes_on(&mut self, plan: &Plan) -> Result<Vec<i64>, Refusal> {
        let on = objects(&plan.about());
        Ok(self.rows("SELECT id FROM sepia.comments WHERE object = ANY($1) ORDER BY id", &[&on])?.iter().map(|r| r.get(0)).collect())
    }

    /// `erasure_preview(object)`: what erasing this record would touch now, for an eraser. Changes nothing.
    pub(crate) fn erasure_preview(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        self.eraser(call)?;
        let (ty, id) = self.visible(call, string_arg(args, "object")?)?;
        let start = (ty.to_string(), id);
        let object = format!("{}/{}", start.0, start.1);
        call.records.push(object.clone());
        let plan = self.plan(&start)?;
        let mut out = self.describe(&plan)?;
        out["object"] = json!(object);
        out["title"] = self.erasure_titles(&start.0, std::slice::from_ref(&start.1))?.first().map(|t| t["title"].clone()).unwrap_or(Value::Null);
        out["open"] = json!(self.open_request(&start)?);
        Ok(out)
    }

    fn open_request(&mut self, start: &Address) -> Result<Option<i64>, Refusal> {
        Ok(self.rows("SELECT id FROM sepia.erasure_requests WHERE object_type = $1 AND object_id = $2 AND state = 'asked'", &[&start.0, &start.1])?.first().map(|r| r.get(0)))
    }

    /// `start_erasure(object, asked_on, asked_how)`: asks for an erasure, which waits in Decisions for another eraser.
    pub(crate) fn start_erasure(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        self.eraser(call)?;
        let (ty, id) = self.visible(call, string_arg(args, "object")?)?;
        let start = (ty.to_string(), id);
        call.records.push(format!("{}/{}", start.0, start.1));
        let asked_on = string_arg(args, "asked_on")?;
        // Today is wherever the person is: the database's own date is still yesterday's just after midnight in Berlin.
        let valid: bool = self
            .rows("SELECT $1::text ~ '^\\d{4}-\\d{2}-\\d{2}$' AND to_date($1, 'YYYY-MM-DD') <= (now() AT TIME ZONE 'Etc/GMT-14')::date", &[&asked_on])
            .map(|r| r.first().is_some_and(|r| r.get(0)))
            .unwrap_or(false);
        if !valid {
            return Err(Refusal::new("bad_date", "`asked_on` is the day the person asked, such as 2026-12-14, and can't be later than today.", "Give the day they asked."));
        }
        let asked_how = string_arg(args, "asked_how")?;
        if !ASKED_HOW.contains(&asked_how) {
            return Err(Refusal::new("bad_how", format!("`{asked_how}` isn't a way to ask."), format!("Use one of {}.", ASKED_HOW.join(", "))));
        }
        if self.open_request(&start)?.is_some() {
            return Err(Refusal::new("already_asked", "An erasure of this record is already waiting in Decisions.", "Wait for it to be decided, or look in Decisions."));
        }
        let plan = self.plan(&start)?;
        if plan.blank.is_empty() && plan.kept.is_empty() && plan.elsewhere.is_empty() {
            return Err(Refusal::new(
                "nothing_personal",
                "Nothing on this record, or on what belongs to it, is marked personal in the model, so there's nothing to erase.",
                "Mark the properties that hold a person's data with `personal: true` in the model, then ask again.",
            ));
        }
        let row = self.rows(
            "INSERT INTO sepia.erasure_requests (object_type, object_id, asked_on, asked_how, started_by) VALUES ($1, $2, $3::text::date, $4, $5) RETURNING id, (asked_on + interval '1 month')::date::text",
            &[&start.0, &start.1, &asked_on, &asked_how, &call.actor.id],
        )?;
        let (request, due): (i64, String) = (row[0].get(0), row[0].get(1));
        Ok(json!({ "id": request, "state": "asked", "due_on": due }))
    }

    /// `erasure(object)` or `erasure(id)`: the erasure requests on a record, or one, for an eraser: each with where it
    /// stands, whether they may decide it, what it touches now while it waits, and its certificate once done.
    pub(crate) fn erasure(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        self.eraser(call)?;
        let ids: Vec<i64> = if let Some(id) = args.get("id").and_then(Value::as_i64) {
            let found = self.rows("SELECT id FROM sepia.erasure_requests WHERE id = $1", &[&id])?;
            if found.is_empty() {
                return Err(no_such_request());
            }
            vec![id]
        } else {
            let (ty, id) = self.visible(call, string_arg(args, "object")?)?;
            let ty = ty.to_string();
            call.records.push(format!("{ty}/{id}"));
            self.rows("SELECT id FROM sepia.erasure_requests WHERE object_type = $1 AND object_id = $2 ORDER BY id DESC", &[&ty, &id])?.iter().map(|r| r.get(0)).collect()
        };
        let mut requests = Vec::new();
        for id in ids {
            requests.push(self.request_view(call, id)?);
        }
        Ok(json!({ "requests": requests }))
    }

    fn request_view(&mut self, call: &mut Call<'_>, id: i64) -> Result<Value, Refusal> {
        let rows = self.rows(
            "SELECT object_type, object_id, asked_on::text, asked_how, state, started_by, started_at::text, decided_by, decided_at::text, note, certificate, audit_id,
                    kept, kept_until::text, kept_erased_by, kept_erased_at::text, kept_audit_id, (asked_on + interval '1 month')::date::text,
                    (asked_on + interval '1 month')::date < current_date, kept_until < current_date
             FROM sepia.erasure_requests WHERE id = $1",
            &[&id],
        )?;
        let r = rows.first().ok_or_else(no_such_request)?;
        let (ty, object_id): (String, String) = (r.get(0), r.get(1));
        let state: String = r.get(4);
        let started_by: String = r.get(5);
        let object = format!("{ty}/{object_id}");
        call.records.push(object.clone());
        let mut out = json!({
            "id": id,
            "object": object,
            "asked_on": r.get::<_, String>(2),
            "asked_how": r.get::<_, String>(3),
            "state": state,
            "started_by": started_by,
            "started_at": r.get::<_, String>(6),
            "decided_by": r.get::<_, Option<String>>(7),
            "decided_at": r.get::<_, Option<String>>(8),
            "note": crate::engine::untrusted(json!(r.get::<_, Option<String>>(9))),
            "due_on": r.get::<_, String>(17),
            "late": state == "asked" && r.get::<_, bool>(18),
        });
        out["title"] = self.erasure_titles(&ty, std::slice::from_ref(&object_id))?.first().map(|t| t["title"].clone()).unwrap_or(Value::Null);
        match state.as_str() {
            "asked" => {
                let mine = started_by == call.actor.id;
                out["you_can_decide"] = json!(!mine);
                if mine {
                    out["why_not"] = json!("asked_it");
                }
                let plan = self.plan(&(ty.clone(), object_id.clone()))?;
                out["preview"] = self.describe(&plan)?;
            }
            "done" => {
                out["certificate"] = r.get::<_, Option<Value>>(10).unwrap_or(Value::Null);
                out["audit_id"] = json!(r.get::<_, Option<i64>>(11));
                let kept: Value = r.get(12);
                let kept_until: Option<String> = r.get(13);
                let kept_erased_at: Option<String> = r.get(15);
                out["kept"] = kept.clone();
                out["kept_until"] = json!(kept_until);
                if kept_erased_at.is_some() {
                    out["kept_erased"] = json!({ "by": r.get::<_, Option<String>>(14), "at": kept_erased_at, "audit_id": r.get::<_, Option<i64>>(16) });
                } else if kept.as_array().is_some_and(|k| !k.is_empty()) && r.get::<_, Option<bool>>(19) == Some(true) {
                    // Their retention has ended, so erasing them waits on a person in Decisions.
                    out["kept_due"] = json!(true);
                    out["you_can_decide"] = json!(true);
                }
            }
            _ => {}
        }
        Ok(out)
    }

    /// `decide_erasure(id, decision, note?)`: approves an erasure and runs it, or declines it. Only an eraser who
    /// didn't ask for it. Once kept records' retention has ended, approving it again erases them too.
    pub(crate) fn decide_erasure(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        self.eraser(call)?;
        let id = args.get("id").and_then(Value::as_i64).ok_or_else(|| Refusal::new("missing_argument", "Say which erasure, with `id`.", "Give its number, from Decisions."))?;
        let decision = string_arg(args, "decision")?;
        let note = optional_string(args, "note").map(|n| n.chars().take(2000).collect::<String>());
        // Lock it, so two people deciding at once decide it once.
        let rows = self.rows(
            "SELECT object_type, object_id, state, started_by, asked_on::text, asked_how, kept, kept_until < current_date, kept_erased_at IS NOT NULL
             FROM sepia.erasure_requests WHERE id = $1 FOR UPDATE",
            &[&id],
        )?;
        let r = rows.first().ok_or_else(no_such_request)?;
        let start: Address = (r.get(0), r.get(1));
        let (state, started_by): (String, String) = (r.get(2), r.get(3));
        let (asked_on, asked_how): (String, String) = (r.get(4), r.get(5));
        let kept: Value = r.get(6);
        let (kept_due, kept_done): (Option<bool>, bool) = (r.get(7), r.get(8));
        call.records.push(format!("{}/{}", start.0, start.1));
        if state == "done" && kept_due == Some(true) && !kept_done && kept.as_array().is_some_and(|k| !k.is_empty()) {
            if decision != "approve" {
                return Err(Refusal::new(
                    "keep_or_erase",
                    "Their retention has ended, so the law no longer keeps them, and erasing them is the only way left to decide this.",
                    "Approve it to erase them.",
                ));
            }
            return self.erase_kept(call, id, &start, &kept);
        }
        if state != "asked" {
            return Err(Refusal::new("already_decided", "This erasure has been decided already.", "Open the record's dossier to see its certificate."));
        }
        if started_by == call.actor.id {
            return Err(Refusal::new(
                "asked_it",
                "You asked for this erasure, so another person cleared for everything approves it.",
                "Ask another manager to decide it in Decisions.",
            ));
        }
        match decision {
            "decline" => {
                self.rows("UPDATE sepia.erasure_requests SET state = 'declined', decided_by = $2, decided_at = now(), note = $3 WHERE id = $1", &[&id, &call.actor.id, &note])?;
                Ok(json!({ "id": id, "state": "declined" }))
            }
            "approve" => {
                let plan = self.plan(&start)?;
                let sending = self.runs_on(&plan.about())?;
                let sending: i64 = self.rows("SELECT count(*) FROM sepia.runs WHERE id = ANY($1) AND state IN ('pending', 'unknown')", &[&sending])?[0].get(0);
                if sending > 0 {
                    return Err(Refusal::new(
                        "still_sending",
                        "Something about them is still on its way to another system.",
                        "Wait until it's done, or settle it in Decisions if it's unknown whether it arrived. Then approve this again.",
                    ));
                }
                let done = self.run_erasure(&plan)?;
                let kept_list: Vec<Value> = plan
                    .kept
                    .iter()
                    .map(|k| json!({ "object": format!("{}/{}", k.address.0, k.address.1), "number": k.number, "finalized_on": k.finalized_on, "until": k.until }))
                    .collect();
                let kept_until = plan.kept.iter().map(|k| k.until.clone()).max();
                let mut certificate = json!({
                    "request": id,
                    "record": format!("{}/{}", start.0, start.1),
                    "asked_on": asked_on,
                    "asked_how": asked_how,
                    "started_by": started_by,
                    "approved_by": call.actor.id,
                    "blanked": done["blanked"],
                    "deleted": done["deleted"],
                    "kept": kept_list,
                    "kept_until": kept_until,
                    "elsewhere": plan.elsewhere.iter().map(|((t, i), s)| json!({ "object": format!("{t}/{i}"), "system": s })).collect::<Vec<_>>(),
                });
                let audit_id = self.certify(call, &certificate, &done["addresses"])?;
                certificate["audit_id"] = json!(audit_id);
                self.rows(
                    "UPDATE sepia.erasure_requests SET state = 'done', decided_by = $2, decided_at = now(), note = $3, certificate = $4, audit_id = $5, kept = $6, kept_until = $7::text::date WHERE id = $1",
                    &[&id, &call.actor.id, &note, &certificate, &audit_id, &json!(kept_list), &kept_until],
                )?;
                for (ty, ids) in &plan.blank {
                    let fields = self.personal(ty);
                    self.rows(
                        "INSERT INTO sepia.erased_records (object_type, object_id, request_id, properties) SELECT $1, unnest($2::text[]), $3, $4",
                        &[ty, ids, &id, &fields],
                    )?;
                }
                Ok(json!({ "id": id, "state": "done", "certificate": certificate }))
            }
            other => Err(Refusal::new("bad_decision", format!("`{other}` isn't a way to decide an erasure."), "Use approve or decline.")),
        }
    }

    /// Blanks, deletes and indexes again everything the plan says, inside the call's transaction. Returns what it did,
    /// by count and address.
    fn run_erasure(&mut self, plan: &Plan) -> Result<Value, Refusal> {
        let compiled = self.compiled;
        let mut by_type = Vec::new();
        let (mut records, mut versions) = (0usize, 0u64);
        for (ty, ids) in &plan.blank {
            let t = &compiled.ontology.object_types[ty];
            let fields = self.personal(ty);
            let mut sets: Vec<String> = fields.iter().flat_map(|name| columns_of(name, &t.properties[name])).map(|(c, _)| format!("{} = NULL", ident(&c))).collect();
            sets.push("_offered = CASE WHEN _offered IS NULL THEN NULL ELSE _offered - $2::text[] END".to_string());
            self.rows(&format!("UPDATE {} SET {} WHERE _id = ANY($1)", table(ty), sets.join(", ")), &[ids, &fields])?;
            let all = plan.all_ids(ty);
            let blanked = self.client.execute(
                "UPDATE sepia.history SET old_value = NULL, new_value = NULL WHERE object_type = $1 AND object_id = ANY($2) AND property = ANY($3) AND (old_value IS NOT NULL OR new_value IS NOT NULL)",
                &[ty, &all, &fields],
            )?;
            records += ids.len();
            versions += blanked;
            by_type.push(json!({ "type": ty, "records": ids.len(), "fields": fields, "versions": blanked }));
        }
        // What a merge kept of the record it took in.
        for ty in plan.blank.keys() {
            let columns: Vec<String> = self.personal(ty).iter().flat_map(|name| columns_of(name, &compiled.ontology.object_types[ty].properties[name])).map(|(c, _)| c).collect();
            let fields = self.personal(ty);
            self.rows(
                "UPDATE sepia.folds SET record = CASE WHEN jsonb_typeof(record -> '_offered') = 'object' THEN jsonb_set(record - $3::text[], '{_offered}', (record -> '_offered') - $4::text[]) ELSE record - $3::text[] END
                 WHERE object_type = $1 AND (into_id = ANY($2) OR from_id = ANY($2)) AND record IS NOT NULL",
                &[ty, &plan.all_ids(ty), &columns, &fields],
            )?;
        }
        let addresses = plan.blank_addresses();
        let about = plan.about();
        let on = self.runs_on(&about)?;
        let runs = self.blank_runs(&on)?;
        let notes = self.notes_on(plan)?;
        self.rows("DELETE FROM sepia.comments WHERE id = ANY($1)", &[&notes])?;
        let (attachments, bytes) = self.delete_documents(&about, false)?;
        let words = self.clear_words(&about, &on, &plan.known, true)?.view();
        self.forget_said(&about)?;
        let search = self.forget_search(&addresses)?;
        Ok(json!({
            "blanked": { "records": records, "versions": versions, "runs": runs, "by_type": by_type },
            "deleted": { "notes": notes.len(), "attachments": attachments, "attachment_bytes": bytes, "search_entries": search, "words": words },
            "addresses": objects(&addresses),
        }))
    }

    /// Blanks the words a person gave in these runs: each parameter the action takes as a string or text, such as a name
    /// or a note, and every one that's words if the model no longer has the action. Returns how many runs it changed.
    fn blank_runs(&mut self, runs: &[i64]) -> Result<u64, Refusal> {
        let rows = self.rows("SELECT r.id, r.object_type, r.action, r.params FROM sepia.runs r WHERE r.id = ANY($1)", &[&runs])?;
        let mut changed = 0;
        for row in rows {
            let (run, ty, action, mut params): (i64, String, String, Value) = (row.get(0), row.get(1), row.get(2), row.get(3));
            let declared = self.object_type(&ty).and_then(|t| t.actions.get(&action));
            let Some(map) = params.as_object_mut() else { continue };
            let worded: Vec<String> = match declared {
                Some(a) => a.params.iter().filter(|(_, p)| p.ty == "string" || p.ty == "text").map(|(n, _)| n.clone()).collect(),
                None => map.iter().filter(|(_, v)| !v.is_number() && !v.is_boolean()).map(|(n, _)| n.clone()).collect(),
            };
            let mut any = false;
            for name in worded {
                if map.get(name.as_str()).is_some_and(|v| !v.is_null()) {
                    map.insert(name.clone(), Value::Null);
                    any = true;
                }
            }
            if any {
                self.rows("UPDATE sepia.runs SET params = $2 WHERE id = $1", &[&run, &params])?;
                changed += 1;
            }
        }
        Ok(changed)
    }

    /// Deletes the documents linked to these records, with their bytes, passages, links and filings. A frozen record's
    /// own document is kept unless `frozen_too`. Returns how many went, and their bytes.
    fn delete_documents(&mut self, addresses: &[Address], frozen_too: bool) -> Result<(u64, i64), Refusal> {
        let (types, ids) = columns(addresses);
        let keep = if frozen_too { "" } else { " AND d.id NOT IN (SELECT document_id FROM sepia.frozen_records WHERE document_id IS NOT NULL)" };
        let rows = self.rows(
            &format!(
                "DELETE FROM sepia.documents d
                 WHERE d.id IN (SELECT l.document_id FROM sepia.document_links l JOIN unnest($1::text[], $2::text[]) AS r (t, i) ON l.object_type = r.t AND l.object_id = r.i){keep}
                 RETURNING d.byte_size"
            ),
            &[&types, &ids],
        )?;
        Ok((rows.len() as u64, rows.iter().map(|r| r.get::<_, i64>(0)).sum()))
    }

    /// Deletes which documents name these records, what documents say of them, and the other names they went by. None of it
    /// is a source's, so it goes for a record a source still fills too.
    fn forget_said(&mut self, addresses: &[Address]) -> Result<(), Refusal> {
        let (types, ids) = columns(addresses);
        for kept in ["document_mentions", "facts", "aliases"] {
            self.client.execute(&format!("DELETE FROM sepia.{kept} m USING unnest($1::text[], $2::text[]) AS r (t, i) WHERE m.object_type = r.t AND m.object_id = r.i"), &[&types, &ids])?;
        }
        Ok(())
    }

    /// Deletes the search entries of these records, then builds the entries of every record
    /// that still says anything again, from what they hold now. Returns how many entries were deleted.
    fn forget_search(&mut self, addresses: &[Address]) -> Result<u64, Refusal> {
        let (types, ids) = columns(addresses);
        let deleted = self.client.execute(
            "DELETE FROM sepia.search s USING unnest($1::text[], $2::text[]) AS r (t, i) WHERE s.object_type = r.t AND s.object_id = r.i",
            &[&types, &ids],
        )?;
        let compiled = self.compiled;
        sepia_search::index::refresh_records(&mut self.client, compiled, &self.checker, addresses).map_err(|_| could_not())?;
        Ok(deleted)
    }

    /// Puts the certificate on the audit log, in the call's transaction, naming the records erased, and gives its id.
    fn certify(&mut self, call: &Call<'_>, certificate: &Value, addresses: &Value) -> Result<i64, Refusal> {
        let compartments: Vec<String> = call.actor.clearance.compartments.iter().cloned().collect();
        let records: Vec<String> = serde_json::from_value(addresses.clone()).unwrap_or_default();
        let version = self.compiled.version.clone();
        let entry = crate::audit::Entry {
            actor_id: &call.actor.id,
            level: call.actor.clearance.level as i32,
            compartments: &compartments,
            model_version: &version,
            tool: "erasure_certificate",
            args: certificate,
            outcome: "ok",
            records: &records,
            ..Default::default()
        };
        self.audit(&entry).map_err(Refusal::from)
    }

    /// Erases what was kept by law, once its retention has ended: the frozen records' personal values and history, their
    /// documents, notes and search entries, and what their freezing kept of them.
    fn erase_kept(&mut self, call: &mut Call<'_>, id: i64, start: &Address, kept: &Value) -> Result<Value, Refusal> {
        let addresses: Vec<Address> = kept
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|k| k["object"].as_str())
            .filter_map(|o| o.split_once('/'))
            .map(|(t, i)| (t.to_string(), i.to_string()))
            .collect();
        let mut plan = Plan { blank: BTreeMap::new(), merged: BTreeMap::new(), kept: Vec::new(), elsewhere: Vec::new(), known: Known::default() };
        for (ty, record) in &addresses {
            if self.owned.contains(ty) && !self.personal(ty).is_empty() {
                plan.blank.entry(ty.clone()).or_default().push(record.clone());
            }
        }
        let mut done = self.run_erasure(&plan)?;
        let (documents, bytes) = self.delete_documents(&addresses, true)?;
        let (types, ids) = columns(&addresses);
        let unfrozen = self.client.execute(
            "UPDATE sepia.frozen_records f SET snapshot = NULL, document_id = NULL, document_sha256 = NULL
             FROM unnest($1::text[], $2::text[]) AS r (t, i)
             WHERE (f.object_type = r.t AND f.object_id = r.i) OR (f.part_of_type = r.t AND f.part_of_id = r.i)",
            &[&types, &ids],
        )?;
        self.forget_said(&addresses)?;
        if plan.blank.is_empty() {
            self.forget_search(&addresses)?;
        }
        done["deleted"]["documents"] = json!(documents);
        done["deleted"]["document_bytes"] = json!(bytes);
        done["deleted"]["snapshots"] = json!(unfrozen);
        let certificate = json!({
            "request": id,
            "record": format!("{}/{}", start.0, start.1),
            "retention_ended": true,
            "approved_by": call.actor.id,
            "blanked": done["blanked"],
            "deleted": done["deleted"],
            "kept_records": objects(&addresses),
        });
        let audit_id = self.certify(call, &certificate, &json!(objects(&addresses)))?;
        self.rows("UPDATE sepia.erasure_requests SET kept_erased_by = $2, kept_erased_at = now(), kept_audit_id = $3 WHERE id = $1", &[&id, &call.actor.id, &audit_id])?;
        Ok(json!({ "id": id, "state": "done", "kept_erased": true, "certificate": certificate, "audit_id": audit_id }))
    }

    /// Which properties of a record an erasure blanked, and when, so its dossier says Erased where they were. Anyone who
    /// may read the record may know this.
    pub(crate) fn erased_of(&mut self, ty: &str, id: &str) -> Result<Option<(BTreeSet<String>, String)>, Refusal> {
        let rows = self.rows("SELECT properties, erased_at::text FROM sepia.erased_records WHERE object_type = $1 AND object_id = $2 ORDER BY erased_at", &[&ty, &id])?;
        let Some(last) = rows.last() else { return Ok(None) };
        let properties = rows.iter().flat_map(|r| r.get::<_, Vec<String>>(0)).collect();
        Ok(Some((properties, last.get(1))))
    }

    /// The erasures waiting on this person, for the decisions queue: those someone else asked for, and those whose kept
    /// records' retention has ended. Nobody but an eraser has any.
    pub(crate) fn erasures_waiting(&mut self, call: &mut Call<'_>, most: i64) -> Result<(Vec<Value>, bool), Refusal> {
        if self.eraser(call).is_err() {
            return Ok((Vec::new(), false));
        }
        let rows = self.rows(
            "SELECT id, object_type, object_id, started_by, started_at::text, (asked_on + interval '1 month')::date::text, (asked_on + interval '1 month')::date < current_date, 'erase'
             FROM sepia.erasure_requests WHERE state = 'asked' AND started_by <> $1
             UNION ALL
             SELECT id, object_type, object_id, started_by, kept_until::text, kept_until::text, false, 'kept'
             FROM sepia.erasure_requests WHERE state = 'done' AND kept_erased_at IS NULL AND kept_until < current_date AND jsonb_array_length(kept) > 0
             ORDER BY 5 LIMIT $2",
            &[&call.actor.id, &(most + 1)],
        )?;
        let more = rows.len() as i64 > most;
        let mut out = Vec::new();
        for r in rows.iter().take(most as usize) {
            let (id, ty, object_id): (i64, String, String) = (r.get(0), r.get(1), r.get(2));
            let title = self.erasure_titles(&ty, std::slice::from_ref(&object_id))?.first().map(|t| t["title"].clone()).unwrap_or(Value::Null);
            out.push(json!({
                "id": id,
                "phase": r.get::<_, String>(7),
                "object": format!("{ty}/{object_id}"),
                "title": title,
                "started_by": r.get::<_, String>(3),
                "since": r.get::<_, String>(4),
                "due_on": r.get::<_, String>(5),
                "late": r.get::<_, bool>(6),
            }));
        }
        Ok((out, more))
    }
}

fn could_not() -> Refusal {
    Refusal::new("cant_run", "The erasure couldn't finish, so nothing was erased.", "Try again in a minute. If it keeps failing, tell whoever runs Sepia.")
}

/// The tools this answers, as the toolkit lists and runs them (see `crate::tools::Tool`).
pub(crate) const TOOLS: &[Tool] = &[
    Tool::unlisted("erasure_preview", |e, c, a| e.erasure_preview(c, a)),
    Tool::unlisted("erasure", |e, c, a| e.erasure(c, a)),
    Tool::unlisted("start_erasure", |e, c, a| e.start_erasure(c, a)),
    Tool::unlisted("decide_erasure", |e, c, a| e.decide_erasure(c, a)),
];
