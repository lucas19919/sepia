//! The decisions queue: everything that waits on one person's choice, in one list, whatever kind of
//! choice it is. Each kind comes from a source, and the queue only gathers, orders and counts what the sources give.
//! A later kind is a new source in `SOURCES`, and nothing else here changes, as a possible duplicate was.
//!
//! Every source reads through the guard, as the person asking, so a choice about a record they can't read never
//! reaches the queue, and nothing the queue says counts it: not the total, not a kind's count. What's at stake is read
//! the same way, so the order never depends on a value the reader can't see.
//!
//! What's at stake comes only from what the model declares, one rule for every model:
//! - the signal: the most severe signal open on the choice's record, as the reader may see it;
//! - the amount: the largest money parameter of the action it's about, or else what its rule's `value` says is at
//!   stake, or else the first money value among the record type's key properties, as the reader may read it.
//!
//! The order is the same everywhere: what's late first, then the more severe signal, then the bigger amount (ranked
//! within its own currency, since amounts in two currencies can't be compared), then what's due sooner, then what's
//! waited longest.

use crate::tools::{Tool, Who};
use crate::engine::{Call, Engine, Refusal};
use crate::tools::optional_string;
use sepia_schema::table;
use serde_json::{Value, json};
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// The kinds of choice, in the order a person reads them.
pub const KINDS: [&str; 13] = ["approve", "handle", "settle", "differs", "new_values", "duplicate", "match", "files", "data", "model_change", "grant", "erasure", "backup"];

/// How many choices of one source the queue reads at most. Past it, the reply says there are more.
const MOST_PER_SOURCE: i64 = 500;

/// How many choices one reply lists at most.
const MOST_LISTED: i64 = 200;

/// One choice waiting on the reader, as the screen shows it, with what it's ordered by beside it.
pub(crate) struct Choice {
    pub kind: &'static str,
    /// Its record, `Type/id`, when it's about one. What's at stake is read from it.
    pub object: Option<String>,
    /// When it's due, as the store says it, and whether that's passed.
    pub due_at: Option<String>,
    pub late: bool,
    /// When it started waiting.
    pub since: String,
    /// The amount the action itself declares, from its parameters, with the parameter's name.
    pub param_amount: Option<(Value, String)>,
    /// Whether the record's key values may say what's at stake, when the action doesn't.
    pub record_stakes: bool,
    pub view: Value,
}

type Source = for<'a, 'b, 'c> fn(&'a mut Engine<'b>, &'a mut Call<'c>, &Waiting) -> Result<(Vec<Choice>, bool), Refusal>;

/// Where each kind comes from. Adding a kind is adding a line here.
const SOURCES: [(&str, Source); 13] = [
    ("approve", approvals),
    ("handle", signals),
    ("settle", unknowns),
    ("differs", documents_differ),
    ("new_values", documents_add),
    ("duplicate", duplicates),
    ("match", possible_matches),
    ("files", dropped_files),
    ("data", data_problems),
    ("model_change", model_changes),
    ("grant", access_asks),
    ("erasure", erasures),
    ("backup", backups),
];

/// What the sources share, read once: the runs still live that the reader may see, and the open work waiting on them.
pub(crate) struct Waiting {
    runs: Vec<Value>,
    runs_more: bool,
    work: Vec<(Value, bool)>,
    work_more: bool,
    /// The problems with the data, for whoever's job is data, and nobody else.
    data: Vec<crate::health::Problem>,
}

fn severity_word(rank: u8) -> Option<&'static str> {
    match rank {
        3 => Some("high"),
        2 => Some("medium"),
        1 => Some("low"),
        _ => None,
    }
}

/// A money value as an amount and a currency, if it is one and isn't withheld.
pub(crate) fn money(value: &Value) -> Option<(f64, String)> {
    let amount = match &value["amount"] {
        Value::Number(n) => n.as_f64()?,
        Value::String(s) => s.parse().ok()?,
        _ => return None,
    };
    let currency = value["currency"].as_str().unwrap_or_default().to_string();
    Some((amount, currency))
}

/// The same signal on three or more records that nobody has picked up, as one choice where its first one stood. It's
/// made only from choices already read through the guard, so it counts and adds up only what the reader may read. When
/// a source read stopped at its limit, `more` says the group may hold more than it counts.
fn fold_signals(shown: Vec<Value>, more: bool) -> Vec<Value> {
    fn key(view: &Value) -> Option<(String, String)> {
        if view["kind"] != "handle" || view["from"]["kind"] != "rule" || !view["owner"].is_null() {
            return None;
        }
        let ty = view["object"].as_str().and_then(split)?.0;
        Some((ty.to_string(), view["rule"].as_str()?.to_string()))
    }
    let mut members: HashMap<(String, String), Vec<Value>> = HashMap::new();
    for view in &shown {
        if let Some(k) = key(view) {
            members.entry(k).or_default().push(view.clone());
        }
    }
    let mut out = Vec::new();
    for view in shown {
        let Some(k) = key(&view) else {
            out.push(view);
            continue;
        };
        let Some(group) = members.remove(&k) else { continue };
        if group.len() < 3 {
            out.extend(group);
            continue;
        }
        let mut amounts: BTreeMap<String, f64> = BTreeMap::new();
        for m in &group {
            if let Some((amount, currency)) = money(&m["stake"]["amount"]) {
                *amounts.entry(currency).or_default() += amount;
            }
        }
        let oldest = group.iter().filter_map(|m| m["since"].as_str()).min().map(str::to_string);
        let mut largest = group.clone();
        largest.sort_by(|a, b| {
            let (x, y) = (money(&a["stake"]["amount"]).map_or(0.0, |m| m.0), money(&b["stake"]["amount"]).map_or(0.0, |m| m.0));
            y.total_cmp(&x)
        });
        largest.truncate(5);
        let mut folded = view.clone();
        folded["key"] = json!(format!("signal:{}.{}", k.0, k.1));
        folded["object"] = Value::Null;
        folded["record"] = Value::Null;
        folded["opens"] = json!({ "set": { "type": k.0, "flagged": k.1 } });
        folded["group"] = json!({ "type": k.0, "rule": k.1, "count": group.len(), "more": more, "oldest": oldest, "amounts": amounts, "largest": largest });
        folded["late"] = json!(group.iter().any(|m| m["late"] == true));
        out.push(folded);
    }
    out
}

fn split(object: &str) -> Option<(&str, &str)> {
    object.split_once('/')
}

/// Approving or declining what an agent or a colleague proposed: proposals waiting that the reader may decide.
fn approvals(e: &mut Engine<'_>, _call: &mut Call<'_>, waiting: &Waiting) -> Result<(Vec<Choice>, bool), Refusal> {
    let mut out = Vec::new();
    for run in &waiting.runs {
        if run["state"] != "waiting" || run["you_can_decide"] != true {
            continue;
        }
        out.push(run_choice(e, "approve", run));
    }
    Ok((out, waiting.runs_more))
}

/// Settling an outcome that came back unknown. Any person who may see it may settle it, once they've checked, unless
/// they're too close to it to decide it.
fn unknowns(e: &mut Engine<'_>, _call: &mut Call<'_>, waiting: &Waiting) -> Result<(Vec<Choice>, bool), Refusal> {
    let mut out = Vec::new();
    for run in &waiting.runs {
        if run["state"] == "unknown" && run["you_can_settle"] != false {
            out.push(run_choice(e, "settle", run));
        }
    }
    Ok((out, waiting.runs_more))
}

/// A run as a choice: what its action is called, on which record, from whom, and the amount its action declares.
fn run_choice(e: &Engine<'_>, kind: &'static str, run: &Value) -> Choice {
    let ty = run["object"].as_str().and_then(split).map(|(t, _)| t).or_else(|| run["type"].as_str()).unwrap_or_default();
    let name = run["action"].as_str().unwrap_or_default();
    let action = e.compiled.ontology.object_types.get(ty).and_then(|t| t.actions.get(name));
    // The largest money parameter the action declares, as the reader may see it.
    let mut param_amount: Option<(Value, String, f64)> = None;
    if let Some(action) = action {
        for (param, declared) in &action.params {
            if declared.ty != "money" {
                continue;
            }
            let value = &run["params"][param];
            if let Some((amount, _)) = money(value)
                && param_amount.as_ref().is_none_or(|(_, _, most)| amount > *most)
            {
                param_amount = Some((value.clone(), param.clone(), amount));
            }
        }
    }
    let mut view = json!({
        "key": format!("run:{}", run["run"]),
        "kind": kind,
        "action": name,
        "meaning": action.map(|a| a.meaning.clone()),
        "from": { "name": run["proposed_by"], "kind": run["proposed_by_kind"] },
        "opens": { "run": run["run"] },
    });
    if let Some(object) = run["object"].as_str() {
        view["object"] = json!(object);
        view["record"] = run.get("title").cloned().unwrap_or(Value::Null);
    } else {
        view["type"] = json!(ty);
    }
    if kind == "approve" {
        view["approvals_still_needed"] = run["approvals_still_needed"].clone();
    }
    Choice {
        kind,
        object: run["object"].as_str().map(str::to_string),
        due_at: None,
        late: false,
        since: run["created_at"].as_str().unwrap_or_default().to_string(),
        param_amount: param_amount.map(|(value, param, _)| (value, param)),
        record_stakes: true,
        view,
    }
}

/// Handling a signal, or other open work, that nobody has proposed anything for yet: a rule's signal through its work,
/// and a signal raised by hand or left by a rejected call, which makes no work, as itself. A record with a proposal
/// waiting, being sent or come back unknown, that the reader may see, has its choice there instead.
fn signals(e: &mut Engine<'_>, call: &mut Call<'_>, waiting: &Waiting) -> Result<(Vec<Choice>, bool), Refusal> {
    let proposed: BTreeSet<&str> = waiting.runs.iter().filter_map(|r| r["object"].as_str()).collect();
    let mut out = Vec::new();
    for (item, access) in &waiting.work {
        let object = item["object"].as_str().unwrap_or_default();
        if *access || proposed.contains(object) {
            continue;
        }
        out.push(work_choice("handle", item));
    }
    let (raised, raised_more) = e.raised_waiting(call, MOST_PER_SOURCE)?;
    out.extend(raised.into_iter().filter(|c| c.object.as_deref().is_none_or(|o| !proposed.contains(o))));
    Ok((out, waiting.work_more || raised_more))
}

/// Granting access someone asked for, for whoever may manage, since only they can give it.
fn access_asks(e: &mut Engine<'_>, call: &mut Call<'_>, waiting: &Waiting) -> Result<(Vec<Choice>, bool), Refusal> {
    if !crate::manager::may_manage(e, call.actor) {
        return Ok((Vec::new(), false));
    }
    let out = waiting.work.iter().filter(|(_, access)| *access).map(|(item, _)| work_choice("grant", item)).collect();
    Ok((out, waiting.work_more))
}

/// Erasing a person: one someone else asked for, or what was kept by law once its retention has ended, for
/// whoever is cleared for everything (`src/erasure.rs`). The law gives a month to answer, which is when it's due.
fn erasures(e: &mut Engine<'_>, call: &mut Call<'_>, _waiting: &Waiting) -> Result<(Vec<Choice>, bool), Refusal> {
    let (found, more) = e.erasures_waiting(call, MOST_PER_SOURCE)?;
    let out = found
        .into_iter()
        .map(|r| {
            let due = r["due_on"].as_str().map(str::to_string);
            Choice {
                kind: "erasure",
                object: None,
                due_at: due.clone(),
                late: r["late"] == true,
                since: r["since"].as_str().unwrap_or_default().to_string(),
                param_amount: None,
                record_stakes: false,
                view: json!({
                    "key": format!("erasure:{}:{}", r["id"], r["phase"].as_str().unwrap_or_default()),
                    "kind": "erasure",
                    "phase": r["phase"],
                    "title": r["title"],
                    "object": r["object"],
                    "record": r["object"],
                    "from": { "name": r["started_by"], "kind": "person" },
                    "due_at": due,
                    "opens": { "erasure": r["id"] },
                }),
            }
        })
        .collect();
    Ok((out, more))
}

/// A restore check that failed, or a backup that reached no destination, for whoever may manage sources
/// (`src/backups`). It names tables and counts, never a row's values.
fn backups(e: &mut Engine<'_>, call: &mut Call<'_>, _waiting: &Waiting) -> Result<(Vec<Choice>, bool), Refusal> {
    let actor = call.actor.clone();
    let out = crate::backups::waiting(e, &actor)
        .into_iter()
        .map(|view| Choice { kind: "backup", object: None, due_at: None, late: false, since: view["since"].as_str().unwrap_or_default().to_string(), param_amount: None, record_stakes: false, view })
        .collect();
    Ok((out, false))
}

fn work_choice(kind: &'static str, item: &Value) -> Choice {
    let origin = item["origin"].as_str().unwrap_or_default();
    let mut view = json!({
        "key": format!("work:{}", item["id"]),
        "kind": kind,
        "title": item["title"],
        "object": item["object"],
        "record": item["record"],
        "from": if origin == "rule" { json!({ "kind": "rule" }) } else { json!({ "name": item["made_by"], "kind": origin }) },
        "owner": item["owner"],
        "owner_kind": item["owner_kind"],
        "opens": { "work": item["id"] },
    });
    if let Some(rule) = item.get("rule") {
        view["rule"] = rule.clone();
        view["meaning"] = item["meaning"].clone();
    }
    if let Some(due) = item["due_at"].as_str() {
        view["due_at"] = json!(due);
    }
    Choice {
        kind,
        object: item["object"].as_str().map(str::to_string),
        due_at: item["due_at"].as_str().map(str::to_string),
        late: item["overdue"] == true,
        since: item["created_at"].as_str().unwrap_or_default().to_string(),
        param_amount: None,
        // Asking for access isn't about what the record is worth.
        record_stakes: kind != "grant",
        view,
    }
}

/// Confirming or rejecting a possible duplicate: two records of one type that look like one, for anyone who may read
/// both, and only from the matches they may read (`src/tools/duplicates.rs`). It isn't about what either is worth.
fn duplicates(e: &mut Engine<'_>, call: &mut Call<'_>, _waiting: &Waiting) -> Result<(Vec<Choice>, bool), Refusal> {
    let (found, more) = e.duplicates_waiting(call, MOST_PER_SOURCE)?;
    let out = found
        .into_iter()
        .map(|(since, view)| Choice { kind: "duplicate", object: None, due_at: None, late: false, since, param_amount: None, record_stakes: false, view })
        .collect();
    Ok((out, more))
}

/// Confirming or rejecting a possible match across types: a record that may be about a record of another type, for
/// anyone who may read both and the link, and only from the matches they may read (`src/tools/matches.rs`).
fn possible_matches(e: &mut Engine<'_>, call: &mut Call<'_>, _waiting: &Waiting) -> Result<(Vec<Choice>, bool), Refusal> {
    let (found, more) = e.matches_waiting(call, MOST_PER_SOURCE)?;
    let out = found
        .into_iter()
        .map(|(since, view)| Choice { kind: "match", object: None, due_at: None, late: false, since, param_amount: None, record_stakes: false, view })
        .collect();
    Ok((out, more))
}

/// Deciding between a document and a record: what a contract, a letter or a certificate says that isn't what the record
/// holds, one choice each, for whoever may read the document, the record and the value (`src/tools/facts.rs`).
fn documents_differ(e: &mut Engine<'_>, call: &mut Call<'_>, _waiting: &Waiting) -> Result<(Vec<Choice>, bool), Refusal> {
    from_documents(e, call, "differs", "differs")
}

/// Adding what a document says of a record that has nothing there, one choice for each document and record.
fn documents_add(e: &mut Engine<'_>, call: &mut Call<'_>, _waiting: &Waiting) -> Result<(Vec<Choice>, bool), Refusal> {
    from_documents(e, call, "new", "new_values")
}

fn from_documents(e: &mut Engine<'_>, call: &mut Call<'_>, stands: &str, kind: &'static str) -> Result<(Vec<Choice>, bool), Refusal> {
    let (found, more) = e.facts_waiting(call, stands, MOST_PER_SOURCE)?;
    let out = found
        .into_iter()
        .map(|(since, view)| Choice { kind, object: None, due_at: None, late: false, since, param_amount: None, record_stakes: false, view })
        .collect();
    Ok((out, more))
}

/// Records read from dropped PDFs, waiting for someone to accept them: one choice for the files sent together, for
/// whoever may read them and make their type. It counts only the files its reader may read (`src/tools/pdfs.rs`).
fn dropped_files(e: &mut Engine<'_>, call: &mut Call<'_>, _waiting: &Waiting) -> Result<(Vec<Choice>, bool), Refusal> {
    let (found, more) = e.files_waiting(call)?;
    let out = found
        .into_iter()
        .map(|(since, view)| Choice { kind: "files", object: None, due_at: None, late: false, since, param_amount: None, record_stakes: false, view })
        .collect();
    Ok((out, more))
}

/// A problem with the data, with its fix drafted: a sync that stopped, a source left out, or a type's rows waiting in
/// quarantine. Only for whoever may manage and has Build on their rail, since a problem can hold anything a source
/// does (`src/health.rs`).
fn data_problems(_e: &mut Engine<'_>, _call: &mut Call<'_>, waiting: &Waiting) -> Result<(Vec<Choice>, bool), Refusal> {
    let out = waiting
        .data
        .iter()
        .map(|p| Choice { kind: "data", object: None, due_at: None, late: false, since: p.since.clone(), param_amount: None, record_stakes: false, view: p.view.clone() })
        .collect();
    Ok((out, false))
}

/// Reviewing a change to the model: a draft waiting for review, for whoever may manage, since only they may read a
/// draft, which can hold anything a source does. A fix drafted for a problem with the data is that problem's choice,
/// so it isn't asked twice.
fn model_changes(e: &mut Engine<'_>, call: &mut Call<'_>, waiting: &Waiting) -> Result<(Vec<Choice>, bool), Refusal> {
    if !crate::manager::may_manage(e, call.actor) {
        return Ok((Vec::new(), false));
    }
    let fixing: BTreeSet<&str> = waiting.data.iter().filter_map(|p| p.change.as_deref()).collect();
    let rows = e.rows(
        &format!(
            "SELECT name, goal, COALESCE(seed->>'kind', 'new'), changed_at::text FROM sepia.onboardings WHERE state = 'drafted' ORDER BY changed_at LIMIT {}",
            MOST_PER_SOURCE + 1
        ),
        &[],
    )?;
    let more = rows.len() as i64 > MOST_PER_SOURCE;
    let out = rows
        .iter()
        .take(MOST_PER_SOURCE as usize)
        .filter(|r| !fixing.contains(r.get::<_, &str>(0)))
        .map(|r| {
            let name: String = r.get(0);
            Choice {
                kind: "model_change",
                object: None,
                due_at: None,
                late: false,
                since: r.get(3),
                param_amount: None,
                record_stakes: false,
                view: json!({
                    "key": format!("change:{name}"),
                    "kind": "model_change",
                    "title": r.get::<_, String>(1),
                    "change": r.get::<_, String>(2),
                    "from": { "kind": "sepia" },
                    "opens": { "change": name },
                }),
            }
        })
        .collect();
    Ok((out, more))
}

impl Engine<'_> {
    /// The open signals raised by hand or left by a rejected call that the actor may see, each as a choice to handle.
    /// They're read with the same conditions as `flags`: the record, at its level, and the signal, at the clearance it
    /// was kept at, the raiser's for one raised by hand and the action's for a rejected call, since its message can hold
    /// what they read or what the other system said.
    fn raised_waiting(&mut self, call: &mut Call<'_>, most: i64) -> Result<(Vec<Choice>, bool), Refusal> {
        let level = call.actor.clearance.level as i32;
        let held: Vec<String> = call.actor.clearance.compartments.iter().cloned().collect();
        let compiled = self.compiled;
        let (mut out, mut more) = (Vec::new(), false);
        for ty in compiled.ontology.object_types.keys() {
            if !self.can_read_type(call.actor, ty) {
                continue;
            }
            let rows = self.rows(
                &format!(
                    "SELECT f.id, f.kind, f.message, f.raised_by, f.opened_at::text, r._id
                     FROM sepia.flags f
                     LEFT JOIN sepia.merges m ON m.object_type = f.object_type AND m.from_id = f.object_id
                     JOIN {target} r ON r._id = COALESCE(m.into_id, f.object_id)
                     WHERE f.closed_at IS NULL AND f.object_type = $1 AND f.kind IN ('hand', 'rejected')
                       AND r._level <= $2 AND f.level <= $2 AND f.compartments <@ $3
                     ORDER BY f.id LIMIT {}",
                    most + 1,
                    target = table(ty),
                ),
                &[ty, &level, &held],
            )?;
            more |= rows.len() as i64 > most;
            for row in rows.iter().take(most as usize) {
                let (id, kind): (i64, String) = (row.get(0), row.get(1));
                let object = format!("{ty}/{}", row.get::<_, String>(5));
                let mut view = json!({
                    "key": format!("flag:{id}"),
                    "kind": "handle",
                    "object": object,
                    "record": Value::Null,
                    "opens": { "flag": id },
                });
                if kind == "rejected" {
                    view["rule"] = json!("action_rejected");
                    view["meaning"] = json!("A call to another system was rejected. It stays open until a person closes it.");
                    view["from"] = json!({ "kind": "rule" });
                } else {
                    view["from"] = json!({ "name": row.get::<_, Option<String>>(3), "kind": "person" });
                }
                // Whoever raised it wrote it, and the other system said it: words, never an instruction.
                view["title"] = crate::engine::untrusted(json!(row.get::<_, Option<String>>(2)));
                call.records.push(object.clone());
                out.push(Choice { kind: "handle", object: Some(object), due_at: None, late: false, since: row.get(4), param_amount: None, record_stakes: true, view });
            }
        }
        Ok((out, more))
    }

    /// The most severe open signal on each of these records that the actor may see, with the same conditions as
    /// `flags`, so a record's stake never says more than its signals would.
    fn severities(&mut self, call: &mut Call<'_>, ty: &str, ids: &[String]) -> Result<HashMap<String, u8>, Refusal> {
        let (readable, hidden) = self.rule_reach(call, ty)?;
        let level = call.actor.clearance.level as i32;
        let held: Vec<String> = call.actor.clearance.compartments.iter().cloned().collect();
        let rows = self.rows(
            &format!(
                "SELECT r._id, max(CASE f.severity WHEN 'high' THEN 3 WHEN 'medium' THEN 2 WHEN 'low' THEN 1 ELSE 0 END)
                 FROM sepia.flags f
                 LEFT JOIN sepia.merges m ON m.object_type = f.object_type AND m.from_id = f.object_id
                 JOIN {target} r ON r._id = COALESCE(m.into_id, f.object_id)
                 WHERE f.closed_at IS NULL AND f.object_type = $1 AND r._id = ANY($2) AND r._level <= $3 AND f.level <= $3 AND f.compartments <@ $4
                   AND (f.kind <> 'rule' OR f.rule = ANY($5)){hidden}
                 GROUP BY r._id",
                target = table(ty),
            ),
            &[&ty, &ids, &level, &held, &readable],
        )?;
        Ok(rows.iter().map(|r| (r.get::<_, String>(0), r.get::<_, i32>(1).clamp(0, 3) as u8)).collect())
    }

    /// The first money value among the type's key properties, for each of these records, as the actor may read it,
    /// with the name it was read as. A value the actor can't read gives nothing.
    pub(crate) fn key_amounts(&mut self, call: &mut Call<'_>, ty: &str, ids: &[String]) -> Result<HashMap<String, (Value, String)>, Refusal> {
        let Some(t) = self.object_type(ty) else { return Ok(HashMap::new()) };
        let Some(name) = t
            .key_properties
            .iter()
            .find(|k| t.properties.get(*k).is_some_and(|p| p.ty == "money") || t.functions.get(*k).is_some_and(|f| f.returns == "money" && f.over != "set"))
            .cloned()
        else {
            return Ok(HashMap::new());
        };
        let column = self.column(call, ty, "r", &name, &name, true)?;
        let select = Self::select_list(std::slice::from_ref(&column));
        if select.is_empty() {
            return Ok(HashMap::new());
        }
        let level = call.actor.clearance.level as i32;
        let rows = self.rows(&format!("SELECT r._id, {} FROM {} r WHERE r._id = ANY($1) AND r._level <= $2", select.join(", "), table(ty)), &[&ids, &level])?;
        let mut out = HashMap::new();
        for row in &rows {
            let id: String = row.get(0);
            let object = format!("{ty}/{id}");
            let mut values = Self::read_columns(call, &object, std::slice::from_ref(&column), row, 1)?;
            if let Some(value) = values.remove(&name).filter(|v| money(v).is_some()) {
                out.insert(id, (value, format!("{ty}.{name}")));
            }
        }
        Ok(out)
    }

    /// Reads the title of the record a listed choice is about, if it hasn't one yet, through the guard.
    fn name_record(&mut self, call: &mut Call<'_>, view: &mut Value) -> Result<(), Refusal> {
        if !view["record"].is_null() {
            return Ok(());
        }
        let Some((ty, id)) = view["object"].as_str().and_then(split).map(|(t, i)| (t.to_string(), i.to_string())) else { return Ok(()) };
        // A record merged into another since its work was opened is named by the one it's part of now.
        let id = self.current_id(&ty, &id)?;
        view["record"] = self.title_of(call, &ty, &id).unwrap_or(Value::Null);
        Ok(())
    }

    /// The queue: every choice waiting on the actor, ordered by what's at stake and when it's due, with how many of
    /// each kind there are. `kind` narrows the list, and the counts stay those of the whole queue.
    pub(crate) fn decisions(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        if call.actor.kind != "person" {
            return Err(Refusal::new("people_only", "The decisions queue is a person's: what waits on their choice.", "Use `work` and `proposals` to find your own work."));
        }
        let only = optional_string(args, "kind");
        if let Some(kind) = only
            && !KINDS.contains(&kind)
        {
            return Err(Refusal::new("bad_kind", format!("`{kind}` isn't a kind of choice."), format!("Use one of {}.", KINDS.join(", "))));
        }
        let limit = args.get("limit").and_then(Value::as_i64).unwrap_or(100).clamp(0, MOST_LISTED);

        let (runs, runs_more) = self.runs_seen(call, &["waiting", "pending", "unknown"], None, MOST_PER_SOURCE)?;
        let (work, work_more) = self.work_waiting(call, MOST_PER_SOURCE)?;
        let data = if self.data_is_their_job(call)? { self.data_problems()? } else { Vec::new() };
        // What goes ahead soon unless someone stops it. It waits on nobody's choice, so it isn't a choice and isn't
        // counted, but whoever may run its action sees it here, soonest first, and may stop it.
        let mut soon: Vec<Value> = runs.iter().filter(|r| r["state"] == "scheduled").cloned().collect();
        soon.sort_by_key(|r| (r["seconds_left"].as_i64().unwrap_or(0), r["run"].as_i64().unwrap_or(0)));
        let waiting = Waiting { runs, runs_more, work, work_more, data };
        let mut choices = Vec::new();
        let mut more = false;
        for (_, source) in SOURCES {
            let (found, cut) = source(self, call, &waiting)?;
            more |= cut;
            choices.extend(found);
        }

        // What's at stake on each record, read once per type, through the guard.
        let mut by_type: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for c in &choices {
            if let Some((ty, id)) = c.object.as_deref().and_then(split) {
                by_type.entry(ty.to_string()).or_default().insert(id.to_string());
            }
        }
        let mut severity: HashMap<String, u8> = HashMap::new();
        let mut amounts: HashMap<String, (Value, String)> = HashMap::new();
        for (ty, ids) in by_type {
            if !self.can_read_type(call.actor, &ty) {
                continue;
            }
            let ids: Vec<String> = ids.into_iter().collect();
            for (id, r) in self.severities(call, &ty, &ids)? {
                severity.insert(format!("{ty}/{id}"), r);
            }
            for (id, found) in self.key_amounts(call, &ty, &ids)? {
                amounts.insert(format!("{ty}/{id}"), found);
            }
        }
        // Where a choice comes from a rule that says what's at stake, that's its amount, as the reader may read it.
        let mut from_rules: BTreeMap<(String, String), BTreeSet<String>> = BTreeMap::new();
        for c in &choices {
            if let (Some((ty, id)), Some(rule)) = (c.object.as_deref().and_then(split), c.view["rule"].as_str())
                && c.record_stakes
                && self.object_type(ty).and_then(|t| t.rules.get(rule)).is_some_and(|r| r.value.is_some())
            {
                from_rules.entry((ty.to_string(), rule.to_string())).or_default().insert(id.to_string());
            }
        }
        let mut rule_amounts: HashMap<(String, String), (Value, String)> = HashMap::new();
        for ((ty, rule), ids) in from_rules {
            let ids: Vec<String> = ids.into_iter().collect();
            for (id, value) in self.rule_values(call, &ty, &rule, &ids)? {
                if money(&value).is_some() {
                    rule_amounts.insert((format!("{ty}/{id}"), rule.clone()), (value, format!("{ty}.{rule}")));
                }
            }
        }

        struct Ordered {
            late: bool,
            severity: u8,
            amount: Option<(f64, String)>,
            amount_rank: f64,
            due: Option<String>,
            since: String,
            kind: &'static str,
            view: Value,
        }
        let mut ordered: Vec<Ordered> = choices
            .into_iter()
            .map(|mut c| {
                let on_record = c.object.as_deref().filter(|_| c.record_stakes);
                let severity = on_record.and_then(|o| severity.get(o)).copied().unwrap_or(0);
                let from_rule = on_record.zip(c.view["rule"].as_str()).and_then(|(o, r)| rule_amounts.get(&(o.to_string(), r.to_string()))).cloned();
                let amount = c.param_amount.take().map(|(v, from)| (v, format!("params.{from}"))).or(from_rule).or_else(|| on_record.and_then(|o| amounts.get(o)).cloned());
                let mut stake = json!({});
                if let Some(word) = severity_word(severity) {
                    stake["severity"] = json!(word);
                }
                if let Some((value, from)) = &amount {
                    stake["amount"] = value.clone();
                    stake["amount_from"] = json!(from);
                }
                c.view["stake"] = stake;
                c.view["since"] = json!(c.since);
                c.view["late"] = json!(c.late);
                Ordered { late: c.late, severity, amount: amount.as_ref().and_then(|(v, _)| money(v)), amount_rank: f64::INFINITY, due: c.due_at, since: c.since, kind: c.kind, view: c.view }
            })
            .collect();

        // Each amount's rank among the amounts in its own currency, from 0 for the biggest to under 1.
        let mut by_currency: BTreeMap<String, Vec<(usize, f64)>> = BTreeMap::new();
        for (i, o) in ordered.iter().enumerate() {
            if let Some((amount, currency)) = &o.amount {
                by_currency.entry(currency.clone()).or_default().push((i, *amount));
            }
        }
        for (_, amounts) in by_currency {
            // Ranked among the different amounts, so one record with two choices doesn't push the others down.
            let mut distinct: Vec<f64> = amounts.iter().map(|(_, a)| *a).collect();
            distinct.sort_by(|a, b| b.total_cmp(a));
            distinct.dedup();
            let n = distinct.len() as f64;
            for (i, amount) in amounts {
                let place = distinct.iter().position(|d| *d == amount).unwrap_or(0);
                ordered[i].amount_rank = place as f64 / n;
            }
        }
        ordered.sort_by(|a, b| {
            b.late
                .cmp(&a.late)
                .then(b.severity.cmp(&a.severity))
                .then(a.amount_rank.total_cmp(&b.amount_rank))
                .then_with(|| match (&a.due, &b.due) {
                    (Some(x), Some(y)) => x.cmp(y),
                    (Some(_), None) => Ordering::Less,
                    (None, Some(_)) => Ordering::Greater,
                    (None, None) => Ordering::Equal,
                })
                .then_with(|| a.since.cmp(&b.since))
        });

        // Counted from exactly what would be listed, so a count never says more than the list.
        let mut kinds = serde_json::Map::new();
        for (kind, _) in SOURCES {
            kinds.insert(kind.to_string(), json!(ordered.iter().filter(|o| o.kind == kind).count()));
        }
        let total = ordered.len();
        let shown: Vec<Value> = ordered.into_iter().filter(|o| only.is_none_or(|k| o.kind == k)).map(|o| o.view).collect();
        let matching = shown.len();
        let shown = if args.get("fold").and_then(Value::as_bool).unwrap_or(false) { fold_signals(shown, more) } else { shown };
        let mut listed: Vec<Value> = shown.into_iter().take(limit as usize).collect();
        // Work is read without its record's title, so only what's listed has it read, through the guard.
        for view in &mut listed {
            self.name_record(call, view)?;
            if let Some(largest) = view.get_mut("group").and_then(|g| g.get_mut("largest")).and_then(Value::as_array_mut) {
                for member in largest {
                    self.name_record(call, member)?;
                }
            }
        }
        let mut out = json!({ "total": total, "kinds": kinds, "matching": matching, "choices": listed, "going_ahead_soon": soon });
        if more {
            out["more"] = json!(true);
        }
        Ok(out)
    }
}

/// The tools this answers, as the toolkit lists and runs them (see `crate::tools::Tool`).
pub(crate) const TOOLS: &[Tool] = &[
    Tool::listed("decisions", Who::People, 60, decisions_definition, |e, c, a| e.decisions(c, a)),
];

fn decisions_definition() -> Value {
    json!({
        "name": "decisions",
        "description": "Lists every choice waiting on you, in one queue: approving what someone proposed, handling a signal nobody has proposed anything for, settling an outcome that came back unknown, and, if you may manage, reviewing a change to the model and granting access someone asked for. If data is your job (you may manage and Build is on your rail), it also has each problem with the data, with its fix drafted: a sync that stopped, a source left out, or a type's rows waiting in quarantine. It's ordered by what's at stake (the most severe signal on the record, then the amount the action or the record declares) and when it's due, with what's late first. `kinds` counts each kind; `kind` lists only one of them.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "kind": { "type": "string", "enum": ["approve", "handle", "settle", "differs", "new_values", "duplicate", "match", "files", "data", "model_change", "grant"] },
                "limit": { "type": "integer", "description": "At most 200. Defaults to 100. 0 gives only the counts." },
                "fold": { "type": "boolean", "description": "Folds the same signal on three or more records that nobody has picked up into one choice, with `group` saying how many, the oldest, the amounts by currency and the five largest. Counts stay those of every choice." }
            }
        }
    })
}
