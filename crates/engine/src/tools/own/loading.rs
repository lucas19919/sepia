//! Reading Sepia's own records from the store, as whoever asks may see them.

use super::*;
use crate::actors::Actor;
use std::collections::{BTreeMap, BTreeSet, HashMap};

impl<'a> Engine<'a> {
    /// Every record of a type the reader may see, newest first, and whether there were more than are read.
    pub(crate) fn own_rows(&mut self, call: &mut Call<'_>, owns: &mut Owns, ty: &'static str) -> Result<(), Refusal> {
        if owns.rows.contains_key(ty) {
            return Ok(());
        }
        let loaded = match ty {
            "Decision" => self.load_decisions(call, Runs::All)?,
            "Signal" => self.load_signals(call, owns)?,
            "Agent" => self.load_agents(call, owns)?,
            "Source" => self.load_sources(call, owns)?,
            "Sync" => self.load_syncs(call)?,
            "Board" => self.load_boards(call)?,
            "Document" => self.documents_set(call, &json!({}))?,
            "ModelChange" => self.load_changes(call, owns)?,
            _ => (Vec::new(), false),
        };
        let (mut rows, more) = loaded;
        in_iso(ty, &mut rows);
        if ty == "Decision" {
            self.add_effects(call, owns, &mut rows)?;
        }
        owns.rows.insert(ty, (rows, more));
        Ok(())
    }

    /// Some decisions, as [`Self::own_rows`] reads them all: the runs `runs` names that the reader may see, newest
    /// first, with their times in ISO 8601 and what came of each. Only these are read, so a page of a list, one
    /// dossier, or an agent's own decisions don't read every run there is.
    pub(super) fn decisions_of(&mut self, call: &mut Call<'_>, owns: &mut Owns, runs: Runs<'_>) -> Result<Vec<Own>, Refusal> {
        let (mut rows, _) = self.load_decisions(call, runs)?;
        in_iso("Decision", &mut rows);
        self.add_effects(call, owns, &mut rows)?;
        Ok(rows)
    }

    /// The ids of every run the reader may see as a decision, newest first, up to [`MOST_OWN`], and whether there were
    /// more: the same runs [`Self::load_decisions`] reads, through the same check, without reading each one in full.
    pub(super) fn listed_runs(&mut self, call: &Call<'_>) -> Result<(Vec<i64>, bool), Refusal> {
        let (mut out, mut before) = (Vec::new(), i64::MAX);
        loop {
            let rows = self.rows(&format!("SELECT id, object_type, object_id, action FROM sepia.runs WHERE id < $1 AND {LISTED} ORDER BY id DESC LIMIT {PAGE}"), &[&before])?;
            let keys: Vec<(String, Option<String>, String)> = rows.iter().map(|r| (r.get(1), r.get(2), r.get(3))).collect();
            let shown = self.runs_visible(call, &keys)?;
            for (row, shown) in rows.iter().zip(shown) {
                before = row.get(0);
                if !shown {
                    continue;
                }
                if out.len() == MOST_OWN {
                    return Ok((out, true));
                }
                out.push(row.get(0));
            }
            if (rows.len() as i64) < PAGE {
                return Ok((out, false));
            }
        }
    }

    /// What happened on each done decision's record after its write, from the signals the reader may see, the same as
    /// Decided says it.
    fn add_effects(&mut self, call: &mut Call<'_>, owns: &mut Owns, rows: &mut [Own]) -> Result<(), Refusal> {
        let done = |o: &Own| o.values.get("state") == Some(&json!("done"));
        if !rows.iter().any(done) {
            return Ok(());
        }
        self.own_rows(call, owns, "Signal")?;
        let by_record = decided::by_record(Self::rows_of(owns, "Signal"));
        for own in rows.iter_mut().filter(|o| done(o)) {
            let ty = own.values.get("record_type").and_then(Value::as_str).unwrap_or_default().to_string();
            let object = own.links.get("record").and_then(|r| r.first()).cloned();
            let Some(finished) = own.values.get("finished_at").and_then(Value::as_str).and_then(decided::seconds) else { continue };
            let effect = self.effect(&ty, object.as_deref(), finished, &by_record);
            let said = match (effect["signals"].as_array().is_some_and(|s| !s.is_empty()), effect["known"] == true) {
                (false, _) => "none",
                (true, true) => "closed",
                (true, false) => "open",
            };
            own.set("effect", json!(said));
        }
        Ok(())
    }

    pub(super) fn rows_of<'o>(owns: &'o Owns, ty: &str) -> &'o [Own] {
        owns.rows.get(ty).map(|(rows, _)| rows.as_slice()).unwrap_or(&[])
    }

    /// The agents the reader is cleared for all of. A person and an agent at the same clearance see the same ones. An
    /// agent also sees itself, as it is now: at what it may read in this session, which its model's limit can hold
    /// below its own clearance, so its record says only what it may read.
    fn visible_agents(&mut self, call: &Call<'_>) -> Result<BTreeMap<String, Actor>, Refusal> {
        let ids: Vec<String> = self.rows("SELECT a.id FROM sepia.agents a JOIN sepia.actors x ON x.id = a.id WHERE x.disabled_at IS NULL ORDER BY a.id", &[])?.iter().map(|r| r.get(0)).collect();
        let mut out = BTreeMap::new();
        for id in ids {
            if call.actor.kind == "agent" && call.actor.id == id {
                out.insert(id, call.actor.clone());
                continue;
            }
            let Ok(agent) = crate::actors::current(&mut self.client, &self.compiled.ontology, &id) else { continue };
            if call.actor.clearance.covers(&agent.clearance) {
                out.insert(id, agent);
            }
        }
        Ok(out)
    }

    /// Decisions: the runs the reader may see, through the same check as everywhere a run shows, so one about a record
    /// they can't read leaves no trace. `runs` says which: every one, some by id, or the ones some actors proposed.
    fn load_decisions(&mut self, call: &mut Call<'_>, runs: Runs<'_>) -> Result<(Vec<Own>, bool), Refusal> {
        let agents = self.visible_agents(call)?;
        let (ids, by): (Option<Vec<i64>>, Option<Vec<String>>) = match runs {
            Runs::All => (None, None),
            Runs::Ids(ids) => (Some(ids.to_vec()), None),
            Runs::By(by) => (None, Some(by.to_vec())),
        };
        let (mut seen, mut more, mut before) = (Vec::new(), false, i64::MAX);
        'pages: loop {
            let rows = self.rows(
                &format!(
                    "SELECT {} FROM sepia.runs WHERE id < $1 AND {LISTED} AND ($2::bigint[] IS NULL OR id = ANY($2)) AND ($3::text[] IS NULL OR actor_id = ANY($3)) ORDER BY id DESC LIMIT {PAGE}",
                    crate::acting::VIEW
                ),
                &[&before, &ids, &by],
            )?;
            let keys: Vec<(String, Option<String>, String)> = rows.iter().map(|r| (r.get(1), r.get(2), r.get(3))).collect();
            let shown = self.runs_visible(call, &keys)?;
            for (row, shown) in rows.iter().zip(shown) {
                before = row.get(0);
                if !shown {
                    continue;
                }
                if seen.len() == MOST_OWN {
                    more = true;
                    break 'pages;
                }
                let ty: String = row.get(1);
                let needed: i32 = row.get(11);
                let view = self.view_of(call, row)?;
                seen.push((view, ty, needed));
            }
            if (rows.len() as i64) < PAGE {
                break;
            }
        }
        let ids: Vec<i64> = seen.iter().filter_map(|(v, _, _)| v["run"].as_i64()).collect();
        // Replies to what each sent, which are read at the decision's level, so only for these.
        let asked: Vec<(i64, String, String)> = seen.iter().filter_map(|(v, ty, _)| Some((v["run"].as_i64()?, ty.clone(), v["action"].as_str()?.to_string()))).collect();
        let mut replies: HashMap<i64, Vec<replies::Reply>> = HashMap::new();
        for reply in self.replies_to(call, &asked)? {
            replies.entry(reply.run).or_default().push(reply);
        }
        let mut decided: HashMap<i64, Vec<String>> = HashMap::new();
        for r in self.rows("SELECT run_id, at::text FROM sepia.approvals WHERE run_id = ANY($1) ORDER BY at", &[&ids])? {
            decided.entry(r.get(0)).or_default().push(r.get(1));
        }
        let mut out = Vec::new();
        for (view, ty, needed) in seen {
            let run = view["run"].as_i64().unwrap_or_default();
            let mut own = Own::new(run.to_string());
            let action = view["action"].as_str().unwrap_or_default().to_string();
            let state = view["state"].as_str().unwrap_or_default().to_string();
            let decisions = view["decisions"].as_array().cloned().unwrap_or_default();
            let times = decided.remove(&run).unwrap_or_default();
            let decision = if decisions.iter().any(|d| d["decision"] == "declined") || state == "declined" {
                "declined"
            } else if state == "withdrawn" {
                "withdrawn"
            } else if state == "stopped" {
                "stopped"
            } else if state == "waiting" {
                "waiting"
            } else if needed == 0 {
                "not_needed"
            } else {
                "approved"
            };
            let last = decisions.last();
            own.set("action", json!(action));
            own.set("record_type", json!(ty));
            own.set("decision", json!(decision));
            own.set("state", json!(state));
            own.set("proposed_by", view["proposed_by"].clone());
            own.set("proposed_by_kind", view.get("proposed_by_kind").cloned().unwrap_or(Value::Null));
            own.set("decided_by", last.map(|d| d["person"].clone()).unwrap_or(Value::Null));
            own.set("reason", view["reason"].clone());
            own.set("note", last.map(|d| d["note"].clone()).unwrap_or(Value::Null));
            own.set("approvals_needed", json!(needed));
            own.set("stopped_by", view.get("stopped_by").cloned().unwrap_or(Value::Null));
            own.set("goes_at", view.get("goes_at").or(view.get("waited_until")).cloned().unwrap_or(Value::Null));
            own.set("proposed_at", view["created_at"].clone());
            own.set("decided_at", times.last().map(|t| json!(t)).unwrap_or(Value::Null));
            own.set("finished_at", view.get("finished_at").cloned().unwrap_or(Value::Null));
            let hours = match (view["created_at"].as_str(), times.last()) {
                (Some(from), Some(to)) => hours_between(from, to).map(|h| json!(h)).unwrap_or(Value::Null),
                _ => Value::Null,
            };
            own.measures.insert("hours_to_decide".into(), hours);
            let about = view.get("title").cloned().unwrap_or(Value::Null);
            let fallback = view["object"].as_str().map(str::to_string).unwrap_or_else(|| format!("a new {ty}"));
            own.title = titled(&action, &about, &fallback);
            if let Some(object) = view["object"].as_str() {
                own.links.insert("record", vec![object.to_string()]);
            }
            let by = view["proposed_by"].as_str().unwrap_or_default();
            if view.get("proposed_by_kind") == Some(&json!("agent")) && agents.contains_key(by) {
                own.links.insert("agent", vec![format!("Agent/{by}")]);
            }
            // What happened to it, in order: proposed, each decision, and how it ended.
            let created = view["created_at"].as_str().unwrap_or_default().to_string();
            own.history.push(("proposed".into(), created.clone(), json!({ "at": created, "kind": "proposed", "by": view["proposed_by"], "by_kind": own.values["proposed_by_kind"], "reason": view["reason"], "action": action, "state": state })));
            for (n, (d, at)) in decisions.iter().zip(&times).enumerate() {
                own.history.push((format!("decided.{}", n + 1), at.clone(), json!({ "at": at, "kind": "decided", "by": d["person"], "decision": d["decision"], "note": d["note"], "action": action })));
            }
            if let Some(finished) = view.get("finished_at").and_then(Value::as_str) {
                let mut event = json!({ "at": finished, "kind": "finished", "state": state, "action": action });
                for key in ["result", "message", "settled_by", "stopped_by"] {
                    if let Some(value) = view.get(key) {
                        event[key] = value.clone();
                    }
                }
                own.history.push(("finished".into(), finished.to_string(), event));
            }
            let answers = replies.remove(&run).unwrap_or_default();
            own.set("replies", json!(answers.len()));
            own.set("answered_at", answers.last().map(|r| json!(r.at)).unwrap_or(Value::Null));
            for reply in answers {
                let id = format!("reply{}", reply.value["reply"]);
                let mut event = reply.value;
                event["action"] = json!(action);
                own.history.push((id, reply.at, event));
            }
            if ["waiting", "scheduled", "pending", "unknown"].contains(&state.as_str()) {
                own.runs.push(run);
            }
            out.push(own);
        }
        Ok((out, more))
    }

    /// Reads `what` of the flags the reader may see, a type at a time: what `load_signals` lists and what a count of
    /// them counts, so the two never say different things.
    pub(super) fn signals_seen(&mut self, call: &mut Call<'_>, what: &str, ending: &str) -> Result<Vec<(String, Vec<postgres::Row>)>, Refusal> {
        let level = call.actor.clearance.level as i32;
        let held: Vec<String> = call.actor.clearance.compartments.iter().cloned().collect();
        let mut out = Vec::new();
        for ty in self.types_of("SELECT DISTINCT object_type FROM sepia.flags", &[])? {
            if self.object_type(&ty).is_none() || !self.can_read_type(call.actor, &ty) {
                continue;
            }
            let (readable, hidden) = self.rule_reach(call, &ty)?;
            let rows = self.rows(
                &format!(
                    "SELECT {what}
                     FROM sepia.flags f
                     LEFT JOIN sepia.merges m ON m.object_type = f.object_type AND m.from_id = f.object_id
                     JOIN {target} r ON r._id = COALESCE(m.into_id, f.object_id)
                     WHERE f.object_type = $1 AND r._level <= $2 AND f.level <= $2 AND f.compartments <@ $3
                       AND (f.kind <> 'rule' OR f.rule = ANY($4)){hidden}
                     {ending}",
                    target = table(&ty),
                ),
                &[&ty, &level, &held, &readable],
            )?;
            out.push((ty, rows));
        }
        Ok(out)
    }

    /// Signals: the flags the reader may see, through the same conditions as `flags` and a record's signals, so one on
    /// a record they can't read, or whose rule reads what they can't, isn't there.
    fn load_signals(&mut self, call: &mut Call<'_>, owns: &mut Owns) -> Result<(Vec<Own>, bool), Refusal> {
        let what = "f.id, f.kind, f.rule, f.severity, f.message, f.opened_at::text, f.closed_at::text, r._id, f.raised_by, f.closed_by, f.run_id";
        let mut found: Vec<Flag> = Vec::new();
        let mut more = false;
        for (ty, rows) in self.signals_seen(call, what, &format!("ORDER BY f.id DESC LIMIT {}", MOST_OWN + 1))? {
            more |= rows.len() > MOST_OWN;
            let objects: Vec<String> = rows.iter().take(MOST_OWN).map(|r| format!("{ty}/{}", r.get::<_, String>(7))).collect();
            let titles = self.titles_by_object(call, &objects)?;
            for (r, object) in rows.iter().zip(objects) {
                found.push(Flag {
                    id: r.get(0),
                    kind: r.get(1),
                    rule: r.get(2),
                    severity: r.get(3),
                    message: r.get(4),
                    opened: r.get(5),
                    closed: r.get(6),
                    title: titles.get(&object).cloned().unwrap_or(Value::Null),
                    object,
                    ty: ty.clone(),
                    raised_by: r.get(8),
                    closed_by: r.get(9),
                    run: r.get(10),
                });
            }
        }
        found.sort_by_key(|f| std::cmp::Reverse(f.id));
        if found.len() > MOST_OWN {
            found.truncate(MOST_OWN);
            more = true;
        }
        // A signal from a refused write links to its decision, if the reader may see that run.
        let runs: Vec<i64> = found.iter().filter_map(|f| f.run).collect();
        let mut visible_runs = BTreeSet::new();
        for r in self.rows("SELECT id, object_type, object_id, action FROM sepia.runs WHERE id = ANY($1)", &[&runs])? {
            let (id, ty, object, action): (i64, String, Option<String>, String) = (r.get(0), r.get(1), r.get(2), r.get(3));
            if self.run_visible(call, &ty, object.as_deref(), &action)? {
                visible_runs.insert(id);
            }
        }
        let now = self.now_text(owns)?;
        let mut out = Vec::new();
        for f in found {
            let Flag { id, kind, rule, severity, message, opened, closed, title, object, ty, raised_by, closed_by, run } = f;
            let mut own = Own::new(id.to_string());
            call.records.push(object.clone());
            own.set("kind", json!(kind));
            own.set("rule", json!(rule));
            own.set("severity", json!(severity));
            own.set("open", json!(closed.is_none()));
            own.set("record_type", json!(ty));
            own.set("message", message.map(|m| untrusted(json!(m))).unwrap_or(Value::Null));
            own.set("raised_by", json!(raised_by));
            own.set("closed_by", json!(closed_by));
            own.set("opened_at", json!(opened));
            own.set("closed_at", json!(closed));
            own.measures.insert("days_open".into(), hours_between(&opened, closed.as_deref().unwrap_or(&now)).map(|h| rounded(h / 24.0, 1)).unwrap_or(Value::Null));
            let lead = match (kind.as_str(), &rule) {
                (_, Some(rule)) => rule.clone(),
                ("hand", _) => "raised_by_hand".to_string(),
                _ => "write_refused".to_string(),
            };
            own.title = titled(&lead, &title, &object);
            own.links.insert("record", vec![object.clone()]);
            if let Some(run) = run.filter(|r| visible_runs.contains(r)) {
                own.links.insert("decision", vec![format!("Decision/{run}")]);
            }
            let meaning = rule.as_deref().and_then(|r| self.object_type(&ty).and_then(|t| t.rules.get(r))).map(|r| r.meaning.clone());
            own.history.push(("opened".into(), opened.clone(), json!({ "at": opened, "kind": "signal_opened", "signal": { "kind": kind, "rule": rule, "severity": severity, "meaning": meaning } })));
            if let Some(closed) = closed {
                own.history.push(("closed".into(), closed.clone(), json!({ "at": closed, "kind": "signal_closed", "by": own.values["closed_by"], "signal": { "kind": kind, "rule": rule, "severity": severity } })));
            }
            out.push(own);
        }
        Ok((out, more))
    }

    /// Agents: those the reader is cleared for all of, with their record as measures over the decisions the reader may
    /// see. So an agent's record says nothing about what it did on records the reader can't read.
    fn load_agents(&mut self, call: &mut Call<'_>, owns: &mut Owns) -> Result<(Vec<Own>, bool), Refusal> {
        let agents = self.visible_agents(call)?;
        // Only the decisions these agents proposed are read, and none at all when the reader sees no agent.
        let proposers: Vec<String> = agents.keys().cloned().collect();
        let decisions = if proposers.is_empty() { Vec::new() } else { self.decisions_of(call, owns, Runs::By(&proposers))? };
        let rows = self.rows(
            "SELECT a.id, a.task, a.handles, a.enabled, a.most_runs_per_day, x.created_at::text FROM sepia.agents a JOIN sepia.actors x ON x.id = a.id WHERE x.disabled_at IS NULL ORDER BY a.id",
            &[],
        )?;
        let compiled = self.compiled;
        let levels = &compiled.ontology.levels;
        let mut out = Vec::new();
        for row in &rows {
            let id: String = row.get(0);
            let Some(agent) = agents.get(&id) else { continue };
            let mut own = Own::new(id.clone());
            own.title = json!(id);
            own.set("task", untrusted(json!(row.get::<_, String>(1))));
            // A signal it takes is named only if the reader may read its type, which matters when it reads itself.
            let handles: Vec<String> = row.get::<_, Vec<String>>(2).into_iter().filter(|h| h.split_once('.').is_some_and(|(ty, _)| self.can_read_type(call.actor, ty))).collect();
            own.set("handles", json!(handles.join(", ")));
            own.set("enabled", json!(row.get::<_, bool>(3)));
            own.set("level", json!(levels.get(agent.clearance.level)));
            own.set("compartments", json!(agent.clearance.compartments.iter().cloned().collect::<Vec<_>>().join(", ")));
            own.set("works_for", json!(agent.works_for));
            own.set("most_actions_per_day", json!(row.get::<_, Option<i32>>(4)));
            own.set("created_at", json!(row.get::<_, String>(5)));
            let mine: Vec<&Own> = decisions.iter().filter(|d| d.values["proposed_by"] == id.as_str()).collect();
            let count = |what: &str| mine.iter().filter(|d| d.values["decision"] == what).count();
            let (approved, declined, alone) = (count("approved"), count("declined"), count("not_needed"));
            own.measures.insert("decision_count".into(), json!(mine.len()));
            own.measures.insert("approved_count".into(), json!(approved));
            own.measures.insert("declined_count".into(), json!(declined));
            own.measures.insert("alone_count".into(), json!(alone));
            own.measures.insert("approval_rate".into(), if approved + declined > 0 { rounded(approved as f64 / (approved + declined) as f64, 3) } else { Value::Null });
            own.measures.insert("last_proposed_at".into(), mine.first().map(|d| d.values["proposed_at"].clone()).unwrap_or(Value::Null));
            let (done, closed, open) = (count_in(&mine, "state", "done"), count_in(&mine, "effect", "closed"), count_in(&mine, "effect", "open"));
            own.measures.insert("done_count".into(), json!(done));
            own.measures.insert("closed_count".into(), json!(closed));
            own.measures.insert("closed_rate".into(), share(closed, open));
            // Its record for each action it proposed, so it can say how one kind of proposal went.
            let mut actions: BTreeMap<String, Vec<&Own>> = BTreeMap::new();
            for d in &mine {
                let action = format!("{}.{}", d.values["record_type"].as_str().unwrap_or_default(), d.values["action"].as_str().unwrap_or_default());
                actions.entry(action).or_default().push(d);
            }
            let by_action: Vec<Value> = actions
                .iter()
                .map(|(action, ds)| {
                    let (approved, declined) = (count_in(ds, "decision", "approved"), count_in(ds, "decision", "declined"));
                    let (closed, open) = (count_in(ds, "effect", "closed"), count_in(ds, "effect", "open"));
                    let meaning = action.split_once('.').and_then(|(ty, a)| self.object_type(ty)?.actions.get(a)).map(|a| json!(a.meaning)).unwrap_or(Value::Null);
                    json!({
                        "part": format!("Agent/{id}#measures.by_action.{action}"),
                        "action": action,
                        "meaning": meaning,
                        "decision_count": ds.len(),
                        "approved_count": approved,
                        "declined_count": declined,
                        "alone_count": count_in(ds, "decision", "not_needed"),
                        "approval_rate": share(approved, declined),
                        "done_count": count_in(ds, "state", "done"),
                        "closed_count": closed,
                        "closed_rate": share(closed, open),
                    })
                })
                .collect();
            own.more.entry("measures").or_default().insert("by_action".into(), json!(by_action));
            own.links.insert("decisions", mine.iter().map(|d| format!("Decision/{}", d.id)).collect());
            for d in mine.iter().take(50) {
                let at = d.values["proposed_at"].as_str().unwrap_or_default().to_string();
                own.history.push((format!("d{}", d.id), at.clone(), json!({ "at": at, "kind": "proposed", "by": id, "by_kind": "agent", "decision": format!("Decision/{}", d.id), "action": d.values["action"], "state": d.values["state"], "outcome": d.values["decision"], "about": d.links.get("record").and_then(|r| r.first()) })));
            }
            self.add_known_world(call, &mut own, agent);
            out.push(own);
        }
        Ok((out, false))
    }

    /// An agent's known world, read at what the agent may read now and at what the reader may read: the types it starts
    /// its next run knowing, the tools those give it, and the types that dropped out, each discovery on its timeline.
    fn add_known_world(&mut self, call: &Call<'_>, own: &mut Own, agent: &Actor) {
        let world: Vec<crate::known::Known> = crate::known::world(self, &agent.id, agent).into_iter().filter(|k| self.can_read_type(call.actor, &k.ty)).collect();
        let (kept, dropped): (Vec<&crate::known::Known>, Vec<&crate::known::Known>) = world.iter().partition(|k| !k.dropped);
        let names = |ks: &[&crate::known::Known]| if ks.is_empty() { Value::Null } else { json!(ks.iter().map(|k| k.ty.as_str()).collect::<Vec<_>>().join(", ")) };
        own.set("known_types", names(&kept));
        own.set("dropped_types", names(&dropped));
        let starting: Vec<String> = kept.iter().map(|k| k.ty.clone()).collect();
        own.measures.insert("known_type_count".into(), json!(starting.len()));
        own.measures.insert("tool_count".into(), json!(crate::toolset::listed(self, agent, &starting, crate::toolset::Surface::Agent).len()));
        for k in &world {
            let at = iso_time(&k.discovered_at);
            let tools = crate::toolset::type_tool_names(self, agent, &k.ty, crate::toolset::Surface::Agent);
            own.history.push((
                format!("known.{}", k.ty),
                at.clone(),
                json!({ "at": at, "kind": "discovered", "by": agent.id, "type": k.ty, "tools": tools, "last_used_at": iso_time(&k.last_used_at), "uses": k.uses, "runs_since": k.runs_since, "dropped": k.dropped }),
            ));
        }
    }

    /// The types each source's bindings fill.
    fn source_types(&self) -> BTreeMap<String, BTreeSet<String>> {
        let mut out: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        if let Some(bindings) = self.compiled.bindings.as_ref() {
            for name in bindings.sources.keys() {
                out.entry(name.clone()).or_default();
            }
            for b in &bindings.bindings {
                for source in b.read_sources() {
                    out.entry(source).or_default().insert(b.object_type.clone());
                }
            }
        }
        out
    }

    /// Sources: each system the live model reads, with its own last sync. Only whether its login is set, never what it
    /// is.
    fn load_sources(&mut self, call: &mut Call<'_>, owns: &mut Owns) -> Result<(Vec<Own>, bool), Refusal> {
        self.own_rows(call, owns, "Sync")?;
        let now = self.now_text(owns)?;
        let types = self.source_types();
        let syncs = Self::rows_of(owns, "Sync");
        let mut last: HashMap<String, (String, Option<String>, Option<i64>, i64)> = HashMap::new();
        for r in self.rows("SELECT source, last_tried::text, last_read::text, rows, COALESCE(jsonb_array_length(CASE WHEN jsonb_typeof(problems) = 'array' THEN problems END), CASE WHEN problems IS NULL OR problems = 'null'::jsonb THEN 0 ELSE 1 END) FROM sepia.source_syncs", &[])? {
            last.insert(r.get(0), (r.get(1), r.get(2), r.get(3), r.get::<_, i32>(4) as i64));
        }
        // A record's id starts with the source it came from, so a waiting row says which source it's from.
        let mut waiting: HashMap<String, i64> = HashMap::new();
        for r in self.rows("SELECT split_part(object_id, ':', 1), count(*) FROM sepia.quarantine WHERE resolved_sync IS NULL GROUP BY 1", &[])? {
            waiting.insert(r.get(0), r.get(1));
        }
        let mut out = Vec::new();
        let declared: Vec<(String, String, Option<String>)> =
            self.compiled.bindings.iter().flat_map(|b| &b.sources).map(|(name, s)| (name.clone(), s.connector.clone(), s.timezone.clone())).collect();
        for (name, connector, timezone) in declared {
            let mut own = Own::new(name.clone());
            own.title = json!(name);
            let filled = types.get(&name).cloned().unwrap_or_default();
            own.set("connector", json!(connector));
            own.set("timezone", json!(timezone));
            own.set("types", json!(filled.iter().cloned().collect::<Vec<_>>().join(", ")));
            own.set("login_set", json!(std::env::var_os(format!("SEPIA_SOURCE_{}_DSN", name.to_uppercase())).is_some()));
            let (tried, read, rows, problems) = last.get(&name).cloned().map(|(t, r, n, p)| (Some(t), r, n, p)).unwrap_or((None, None, None, 0));
            own.set("healthy", json!(read.is_some() && read == tried && problems == 0));
            own.set("last_tried_at", json!(tried));
            own.set("last_read_at", json!(read));
            own.set("rows", json!(rows));
            own.set("problems", json!(problems));
            own.measures.insert("hours_since_read".into(), read.as_deref().and_then(|r| hours_between(r, &now)).map(|h| json!(h)).unwrap_or(Value::Null));
            let loaded: Vec<String> = syncs.iter().filter(|s| s.links.get("sources").is_some_and(|l| l.contains(&format!("Source/{name}")))).map(|s| format!("Sync/{}", s.id)).collect();
            own.measures.insert("sync_count".into(), json!(loaded.len()));
            own.measures.insert("rows_in_quarantine".into(), json!(waiting.get(&name).copied().unwrap_or(0)));
            own.links.insert("syncs", loaded);
            out.push(own);
        }
        Ok((out, false))
    }

    /// Syncs: each load of the store, with what it found, summed over the types it loaded.
    fn load_syncs(&mut self, _call: &mut Call<'_>) -> Result<(Vec<Own>, bool), Refusal> {
        let types = self.source_types();
        let rows = self.rows(&format!("SELECT id, version, started_at::text, stats FROM sepia.syncs ORDER BY id DESC LIMIT {}", MOST_OWN + 1), &[])?;
        let more = rows.len() > MOST_OWN;
        let mut out = Vec::new();
        for row in rows.iter().take(MOST_OWN) {
            let id: i64 = row.get(0);
            let mut own = Own::new(id.to_string());
            let started: String = row.get(2);
            own.title = json!(format!("Sync {id}: {}", started.get(..16).unwrap_or(&started)));
            own.set("started_at", json!(started));
            own.set("model_version", json!(row.get::<_, String>(1)));
            let stats: Value = row.get::<_, Option<Value>>(3).unwrap_or(Value::Null);
            let by_type = stats["types"].as_object().cloned().unwrap_or_default();
            for key in ["seen", "created", "changed", "merged", "missing", "quarantined"] {
                let sum: i64 = by_type.values().filter_map(|t| t[key].as_i64()).sum();
                own.set(key, if by_type.is_empty() { Value::Null } else { json!(sum) });
            }
            own.measures.insert("type_count".into(), json!(by_type.len()));
            let sources: Vec<String> = types.iter().filter(|(_, filled)| filled.iter().any(|t| by_type.contains_key(t))).map(|(s, _)| format!("Source/{s}")).collect();
            own.links.insert("sources", sources);
            own.history.push(("started".into(), started.clone(), json!({ "at": started, "kind": "sync_started" })));
            out.push(own);
        }
        Ok((out, more))
    }

    /// Boards: the person's own and those shared with them, by themselves or through a team, under the title they may
    /// read. Reading them makes nothing, not even a home board.
    fn load_boards(&mut self, call: &mut Call<'_>) -> Result<(Vec<Own>, bool), Refusal> {
        let me = call.actor.id.clone();
        let rows = self.rows(
            &format!(
                "SELECT d.id, d.title, d.is_home, d.owner, d.about_type, d.writer_level, d.writer_compartments,
                        (SELECT count(*) FROM sepia.widgets w WHERE w.dashboard_id = d.id), d.created_at::text
                 FROM sepia.dashboards d
                 WHERE d.owner = $1 OR {}
                 ORDER BY d.id",
                crate::dashboards::shared_with(1)
            ),
            &[&me],
        )?;
        let mut out = Vec::new();
        for r in &rows {
            let id: i64 = r.get(0);
            let owner: String = r.get(3);
            let (level, compartments) = crate::dashboards::stamp(&mut self.client, &self.compiled.ontology.levels, &owner, r.get(5), r.get(6));
            let name = crate::dashboards::board_title(call.actor, &owner, level, &compartments, r.get::<_, String>(1));
            let mut own = Own::new(id.to_string());
            own.title = json!(name);
            own.set("name", json!(name));
            own.set("owner", json!(owner));
            own.set("home", json!(r.get::<_, bool>(2) && owner == me));
            own.set("shared", json!(owner != me));
            own.set("charts", json!(r.get::<_, i64>(7)));
            own.set("about_type", json!(r.get::<_, Option<String>>(4).filter(|ty| self.can_read_type(call.actor, ty))));
            own.set("created_at", json!(r.get::<_, String>(8)));
            out.push(own);
        }
        Ok((out, false))
    }

    /// Changes to the model, newest first. Their goals can hold anything a source does, so they're marked untrusted.
    fn load_changes(&mut self, _call: &mut Call<'_>, owns: &mut Owns) -> Result<(Vec<Own>, bool), Refusal> {
        let now = self.now_text(owns)?;
        let rows = self.rows(
            &format!(
                "SELECT name, goal, COALESCE(seed->>'kind', 'new'), state, version, started_at::text, changed_at::text FROM sepia.onboardings ORDER BY changed_at DESC, name LIMIT {}",
                MOST_OWN + 1
            ),
            &[],
        )?;
        let more = rows.len() > MOST_OWN;
        let mut out = Vec::new();
        for r in rows.iter().take(MOST_OWN) {
            let name: String = r.get(0);
            let mut own = Own::new(name.clone());
            let goal = untrusted(json!(r.get::<_, String>(1)));
            own.title = goal.clone();
            own.set("name", json!(name));
            own.set("goal", goal);
            own.set("kind", json!(r.get::<_, String>(2)));
            own.set("state", json!(r.get::<_, String>(3)));
            own.set("version", json!(r.get::<_, Option<String>>(4)));
            let (started, changed): (String, String) = (r.get(5), r.get(6));
            own.set("started_at", json!(started));
            own.set("changed_at", json!(changed));
            own.measures.insert("days_open".into(), hours_between(&started, &now).map(|h| rounded(h / 24.0, 1)).unwrap_or(Value::Null));
            own.history.push(("started".into(), started.clone(), json!({ "at": started, "kind": "started" })));
            if changed != started {
                own.history.push(("changed".into(), changed.clone(), json!({ "at": changed, "kind": "changed", "state": r.get::<_, String>(3) })));
            }
            out.push(own);
        }
        Ok((out, more))
    }
}
