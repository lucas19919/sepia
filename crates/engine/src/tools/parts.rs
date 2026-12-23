//! Inline child grids: a record's parts, such as an invoice's lines or a project's tasks, as a grid on
//! its dossier and in the dialog that makes it. Nothing here knows any kind of record: an installed app's
//! `inline_parts`, or a `documents` entry's `parts`, name the link, the columns and the actions (see
//! `sepia_schema::parts`).
//!
//! `parts` reads a record's grids at the reader's clearance. A grid over rows they can't read, or through a link they
//! can't, isn't there. A column they can't read is left out, and so is a total that multiplies one. An action is
//! offered only to someone who may run it without an approval and may read every column it takes, so a reader who may
//! not see a line's price gets the grid read-only. A frozen record's grid offers nothing: it's locked.
//!
//! `save_parts` saves rows: each add, edit or remove is the pack's own action, run as the person through `run_action`,
//! in order, so each has the guard, the freeze check, `allowed_if` and its own line on the audit log, as a run from its
//! form does. The first that's refused stops the rest, and what ran before it stays done. The call is logged as one
//! beside them, with what came of it.

use super::*;
use crate::actors::Actor;
use crate::engine::Audited;
use sepia_schema::parts::{Part, child_of, row_param};
use std::time::Instant;

/// The most rows a grid reads, and the most changes one save makes.
const MOST_ROWS: i64 = 500;
/// The reason a row's run gives, when the screen gives none.
const SAVED_IN_GRID: &str = "Saved in its grid.";

/// A value as CEL writes it, for the filter that leaves out rows taken off by their own values.
fn cel_literal(value: &Value) -> Option<String> {
    match value {
        Value::String(s) => Some(format!("'{}'", s.replace('\\', "\\\\").replace('\'', "\\'"))),
        Value::Bool(b) => Some(b.to_string()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn refused_change(code: &str, message: impl Into<String>, fix: impl Into<String>) -> Refusal {
    Refusal::new(code, message, fix)
}

impl<'a> Engine<'a> {
    /// Whether the reader may run an action on a type from a grid: it's there and works on a record, they're cleared to
    /// run it, and nobody has to approve it.
    fn runs_in_grid(&self, call: &Call<'_>, ty: &str, action: &str) -> bool {
        self.object_type(ty).and_then(|t| t.actions.get(action).map(|a| (t, a))).is_some_and(|(t, a)| a.target != "none" && call.actor.clearance.covers(&self.run_need(ty, action)) && Self::eyes_of(t, action) == 0)
    }

    /// The parameters of an action a grid fills from its columns, each described as a form describes it. None if the
    /// action takes a column the reader can't read, or needs a value the grid has no column for.
    fn grid_params(&self, ty: &str, action: &str, part: &Part, shown: &[String], row_param: Option<&str>) -> Option<Map<String, Value>> {
        let a = self.object_type(ty)?.actions.get(action)?;
        let mut out = Map::new();
        for (name, p) in &a.params {
            if row_param == Some(name.as_str()) {
                continue;
            }
            let column = part.columns.contains(name);
            if column && !shown.contains(name) {
                return None;
            }
            if !column {
                if p.required {
                    return None;
                }
                continue;
            }
            let mut described = json!({ "type": p.ty, "required": p.required, "meaning": p.meaning });
            if !p.values.is_empty() {
                described["values"] = json!(p.values);
            }
            if let Some(unit) = &p.unit {
                described["unit"] = json!(unit);
            }
            out.insert(name.clone(), described);
        }
        Some(out)
    }

    /// A grid as the reader may see it, with no rows yet: its columns, what each action takes, and its total. Nothing
    /// if they may read none of it.
    fn grid_for(&self, call: &mut Call<'_>, part: &Part) -> Option<(Value, String)> {
        let ontology = &self.compiled.ontology;
        let (child, _) = child_of(ontology, &part.ty, &part.link)?;
        if !self.can_read_type(call.actor, &child) || !self.may_read_path(call, &part.ty, &part.link) {
            call.withheld.push(format!("{}.{}", part.ty, part.link));
            return None;
        }
        let shown: Vec<String> = part.columns.iter().filter(|c| self.may_read_path(call, &child, c)).cloned().collect();
        if shown.is_empty() {
            call.withheld.push(format!("{}.{}", part.ty, part.link));
            return None;
        }
        let add = part
            .add_action
            .as_deref()
            .filter(|a| self.runs_in_grid(call, &part.ty, a))
            .and_then(|a| self.grid_params(&part.ty, a, part, &shown, None).map(|params| json!({ "action": a, "params": params })));
        let edit = part
            .edit_action
            .as_deref()
            .filter(|a| self.runs_in_grid(call, &child, a))
            .and_then(|a| self.grid_params(&child, a, part, &shown, None).filter(|p| !p.is_empty()).map(|params| json!({ "action": a, "params": params })));
        let remove = part.remove.as_ref().and_then(|r| {
            let on_row = self.object_type(&child).is_some_and(|c| c.actions.contains_key(&r.action));
            let (ty, param) = if on_row { (child.as_str(), None) } else { (part.ty.as_str(), row_param(ontology, &part.ty, &r.action, &child)) };
            if !self.runs_in_grid(call, ty, &r.action) || (!on_row && param.is_none()) {
                return None;
            }
            // Values it's run with have to be ones the reader may give: each is read like the column of the same name.
            if !r.params.keys().all(|k| !part.columns.contains(k) || shown.contains(k)) {
                return None;
            }
            Some(json!({ "action": r.action, "on": if on_row { "row" } else { "parent" }, "param": param, "params": r.params }))
        });
        let mut columns = Vec::new();
        for name in &shown {
            let mut shape = self.path_shape(&child, name);
            let given = |a: &Option<Value>| a.as_ref().and_then(|a| a["params"].get(name)).cloned();
            if let Some(p) = given(&add).or_else(|| given(&edit)) {
                if let Some(values) = p.get("values") {
                    shape["values"] = values.clone();
                }
                shape["required"] = p["required"].clone();
            }
            shape["add"] = json!(given(&add).is_some());
            shape["edit"] = json!(given(&edit).is_some());
            columns.push(shape);
        }
        let total = if part.total.is_empty() {
            Value::Null
        } else if part.total.iter().all(|c| shown.contains(c)) {
            json!({ "of": part.total })
        } else {
            call.withheld.push(format!("{}.{}.total", part.ty, part.link));
            json!({ "withheld": true })
        };
        let grid = json!({
            "link": part.link,
            "label": part.label,
            "type": child,
            "columns": columns,
            "sort": part.sort.as_ref().filter(|s| self.may_read_path(call, &child, s)),
            "add": add,
            "edit": edit,
            "remove": remove,
            "total": total,
            "frozen": false,
        });
        Some((grid, child))
    }

    /// Whether a record is frozen, as a grid on it says so: when, and its number where the reader may read it.
    fn frozen_note(&mut self, call: &Call<'_>, ty: &str, id: &str) -> Result<Option<Value>, Refusal> {
        let rows = self.rows("SELECT number, to_char(frozen_at, 'YYYY-MM-DD'), part_of_type FROM sepia.frozen_records WHERE object_type = $1 AND object_id = $2", &[&ty, &id])?;
        let Some(row) = rows.first() else { return Ok(None) };
        let (number, at): (Option<String>, String) = (row.get(0), row.get(1));
        let number_readable = self.document_spec(ty)?.and_then(|(s, _)| s.number).is_some_and(|p| call.actor.clearance.covers(&self.checker.member_need(ty, &p)));
        Ok(Some(json!({ "at": at, "number": if number_readable { number } else { None } })))
    }

    /// The rows of one grid on a record: its parts the reader may read, in its order, with the columns they may read.
    /// Rows its remove action took off by their own values, such as a dropped task, aren't rows any more.
    fn grid_rows(&mut self, call: &mut Call<'_>, part: &Part, grid: &Value, ty: &str, id: &str, child: &str) -> Result<Value, Refusal> {
        let translator = Translator::new(&self.compiled.ontology, Mode::Guarded(call.actor.clearance.level), None, &self.next);
        let (_, ids) = translator.link_ids(ty, &part.link, &text(id)).map_err(cant_translate)?;
        let fields: Vec<String> = grid["columns"].as_array().into_iter().flatten().filter_map(|c| c["path"].as_str()).map(str::to_string).collect();
        let removed: Option<String> = part.remove.as_ref().and_then(|r| {
            let ours = self.object_type(child).is_some_and(|c| c.actions.contains_key(&r.action));
            if !ours || r.params.is_empty() || !r.params.keys().all(|k| self.may_read_path(call, child, k)) {
                return None;
            }
            let each: Option<Vec<String>> = r.params.iter().map(|(k, v)| cel_literal(v).map(|v| format!("{k} == {v}"))).collect();
            each.map(|each| format!("!({})", each.join(" && ")))
        });
        let sort = grid["sort"].as_str().map(str::to_string);
        self.list(call, Listing { ty: child, wheres: vec![format!("r._id IN ({ids})")], filter: removed.as_deref(), fields, sort: sort.as_deref(), descending: false, limit: MOST_ROWS, offset: 0 })
    }

    /// `parts`: a record's grids, or with `type` in place of `object`, the grids of a record about to be made, with no
    /// rows. `link` picks one.
    pub(super) fn parts(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        let wanted = optional_string(args, "link");
        let record = match optional_string(args, "object") {
            Some(object) => {
                let (ty, id) = self.visible(call, object)?;
                Some((ty.to_string(), id))
            }
            None => None,
        };
        let ty = match &record {
            Some((ty, _)) => ty.clone(),
            None => {
                let ty = string_arg(args, "type")?;
                self.readable_type(call, ty)?;
                ty.to_string()
            }
        };
        let apps = self.installed_apps()?;
        let parts: Vec<Part> = sepia_schema::parts::parts_of(&apps, &self.compiled.ontology, &ty).into_iter().filter(|p| wanted.is_none_or(|w| w == p.link)).collect();
        let frozen = match &record {
            Some((ty, id)) => self.frozen_note(call, ty, id)?,
            None => None,
        };
        let mut grids = Vec::new();
        for part in &parts {
            let Some((mut grid, child)) = self.grid_for(call, part) else { continue };
            if let Some(note) = &frozen {
                // A frozen record's parts are frozen with it, so its grid is only read.
                grid["frozen"] = note.clone();
                for key in ["add", "edit", "remove"] {
                    grid[key] = Value::Null;
                }
                for column in grid["columns"].as_array_mut().into_iter().flatten() {
                    column["add"] = json!(false);
                    column["edit"] = json!(false);
                }
            }
            if let Some((ty, id)) = &record {
                let listed = self.grid_rows(call, part, &grid, ty, id, &child)?;
                grid["rows"] = json!(listed["records"].as_array().into_iter().flatten().map(|r| json!({ "object": r["object"], "values": r["fields"] })).collect::<Vec<_>>());
                grid["more"] = json!(listed["total"].as_i64().unwrap_or(0) > listed["returned"].as_i64().unwrap_or(0));
            } else {
                grid["rows"] = json!([]);
            }
            grids.push(grid);
        }
        if let Some(w) = wanted
            && grids.is_empty()
        {
            return Err(Refusal::new("not_found", format!("{ty} has no grid of `{w}` that you can open."), "Use `parts` without `link` to see its grids."));
        }
        let mut out = json!({ "type": ty, "grids": grids });
        if let Some((ty, id)) = &record {
            out["object"] = json!(format!("{ty}/{id}"));
            call.records.push(format!("{ty}/{id}"));
        }
        Ok(out)
    }

    /// `save_parts`: rows of one grid saved in order, each by its own action, as its own call. It's logged as one call
    /// too, with what came of it, beside each read and run it made.
    pub(crate) fn save_parts(&mut self, actor: &Actor, args: &Value, started: Instant) -> Value {
        let outcome = self.save_rows(actor, args);
        let compartments = actor.clearance.compartments.iter().cloned().collect();
        let audited = Audited { id: &actor.id, level: actor.clearance.level as i32, compartments, via: actor.via.as_deref() };
        self.finish(audited, "save_parts", args, outcome, Vec::new(), Vec::new(), None, started)
    }

    fn save_rows(&mut self, actor: &Actor, args: &Value) -> Result<Value, Refusal> {
        let object = string_arg(args, "object")?.to_string();
        let link = string_arg(args, "link")?.to_string();
        let key = string_arg(args, "key")?.to_string();
        let reason = optional_string(args, "reason").filter(|r| !r.trim().is_empty()).unwrap_or(SAVED_IN_GRID).to_string();
        let changes = args.get("changes").and_then(Value::as_array).filter(|c| !c.is_empty()).ok_or_else(|| {
            refused_change("missing_argument", "`changes` is required: the rows to save, in order.", "Give `changes`, each `{ do: add | edit | remove, row, values }`.")
        })?;
        if changes.len() as i64 > MOST_ROWS {
            return Err(refused_change("too_many", format!("A save takes at most {MOST_ROWS} rows."), "Save them in parts."));
        }
        // The grid as this person sees it now, read through the guard as its own call, so a change can only be one
        // it offers them, on one of its own rows.
        let read = self.call(actor, "parts", &json!({ "object": object, "link": link }));
        if let Some(code) = read.get("error").and_then(Value::as_str) {
            return Err(refused_change(code, read["message"].as_str().unwrap_or_default(), read["fix"].as_str().unwrap_or_default()));
        }
        let grid = read["grids"][0].clone();
        let object = read["object"].as_str().unwrap_or(&object).to_string();
        let rows: Vec<&str> = grid["rows"].as_array().into_iter().flatten().filter_map(|r| r["object"].as_str()).collect();
        let locked = || {
            if grid["frozen"].is_object() {
                refused_change("frozen", "Its record is finalized, so its rows can't be changed.", "A finalized record stays as it was frozen. Correct it with one of its corrections, such as a credit note.")
            } else {
                refused_change("not_allowed", "You can't change these rows here.", "Ask someone who may, or use the record's own actions.")
            }
        };
        let mut done = Vec::new();
        let mut refused = Value::Null;
        for (i, change) in changes.iter().enumerate() {
            let what = change["do"].as_str().unwrap_or_default();
            let row = change["row"].as_str();
            let values = change["values"].as_object().cloned().unwrap_or_default();
            let planned: Result<(Value, String, Map<String, Value>), Refusal> = (|| {
                if what != "add" && !row.is_some_and(|r| rows.contains(&r)) {
                    return Err(refused_change("not_a_row", format!("`{}` isn't one of {object}'s rows of `{link}`.", row.unwrap_or("")), "Name one of the rows `parts` gives."));
                }
                let offered = |key: &str| grid[key].as_object().cloned().ok_or_else(locked);
                let fill = |action: &Map<String, Value>| -> Result<Map<String, Value>, Refusal> {
                    let takes = action.get("params").and_then(Value::as_object).cloned().unwrap_or_default();
                    for name in values.keys() {
                        if !takes.contains_key(name) {
                            return Err(refused_change("not_a_column", format!("This grid doesn't change `{name}` here."), format!("Give only {}.", takes.keys().cloned().collect::<Vec<_>>().join(", "))));
                        }
                    }
                    Ok(values.clone())
                };
                match what {
                    "add" => {
                        let add = offered("add")?;
                        Ok((json!({ "object": object }), add["action"].as_str().unwrap_or_default().to_string(), fill(&add)?))
                    }
                    "edit" => {
                        let edit = offered("edit")?;
                        Ok((json!({ "object": row }), edit["action"].as_str().unwrap_or_default().to_string(), fill(&edit)?))
                    }
                    "remove" => {
                        let remove = offered("remove")?;
                        let mut params = remove.get("params").and_then(Value::as_object).cloned().unwrap_or_default();
                        let target = if remove["on"] == "row" {
                            json!({ "object": row })
                        } else {
                            params.insert(remove["param"].as_str().unwrap_or_default().to_string(), json!(row));
                            json!({ "object": object })
                        };
                        Ok((target, remove["action"].as_str().unwrap_or_default().to_string(), params))
                    }
                    _ => Err(refused_change("bad_change", format!("Change {} says `do: {what}`.", i + 1), "Say `add`, `edit` or `remove`.")),
                }
            })();
            let (target, action, params) = match planned {
                Ok(planned) => planned,
                Err(r) => {
                    refused = json!({ "at": i, "error": r.code, "message": r.message, "fix": r.fix });
                    break;
                }
            };
            let mut one = target;
            one["action"] = json!(action);
            one["params"] = Value::Object(params);
            one["reason"] = json!(reason);
            one["key"] = json!(format!("{key}:{i}"));
            let ran = self.call(actor, "run_action", &one);
            if let Some(code) = ran.get("error") {
                refused = json!({ "at": i, "error": code, "message": ran["message"], "fix": ran["fix"] });
                break;
            }
            let made = ran["changed"].as_array().and_then(|c| c.iter().find(|c| c["created"] == true)).and_then(|c| c["object"].as_str()).map(str::to_string);
            done.push(json!({ "at": i, "do": what, "run": ran["run"], "state": ran["state"], "row": made.or(row.map(str::to_string)) }));
        }
        Ok(json!({ "object": object, "link": link, "done": done, "refused": refused }))
    }
}

/// The tools this answers, as the toolkit lists and runs them (see `crate::tools::Tool`).
pub(crate) const TOOLS: &[Tool] = &[
    Tool::unlisted("parts", |e, c, a| e.parts(c, a)),
];
