//! The apps the live model has installed, and their views, for an app's own place: each entry a tab,
//! with its columns, filters and buttons. It's read at the reader's clearance. A view over a type they can't read, a
//! column or filter that reads what they can't, an action they can't run and an agent that handles a flag they can't
//! see are left out, and nothing says how many were. An app with nothing left for them isn't listed at all.
//!
//! The apps come from the review the live model was published with, which says which apps it has, what each one's
//! views are over, and under which names its types were installed.
//!
//! An overview tab is its widgets and quick actions, each shown only to someone cleared for everything it reads or
//! runs. One that isn't is left out with no trace: the others in its row widen to fill it,
//! and a tab with no widget left isn't there. `overview` reads the widgets left, each through
//! `analysis`, `query`, `flags` or `decisions` in the same call, so every number is the reader's own and every number,
//! bar and row opens its records.
//!
//! A calendar is a type's records placed on days by a date: it's there only for someone who may read that date,
//! and its late and open marks only when they may read those too. Its records are read through `query`, as a table's
//! are, so one above the reader's clearance is on no day. A table's `quick_edit` fields are each given with the first of
//! the field's own actions the reader may run (see `sepia_schema::apps::field_actions`), and whether it needs its form:
//! one that asks for more than the value, or has to be approved, isn't run in place. Its `queue_mode` names the property
//! to call and the action that logs a call, each only if the reader may read or run it.

use super::*;
use super::analysis::last_months;
use sepia_schema::apps::{MEASURED, PERIODS, Reached, field_actions, reach};

/// How many records or flags a widget lists when its app.yaml doesn't say.
const LISTED: i64 = 6;

/// How many filters an overview is read with at once.
const MOST_FILTERS: usize = 12;

/// The one answer to a filter an overview can't take: on a type or path that isn't there, one the reader can't read, a
/// record they can't read, or a value that isn't one. It's the same for each, so it says nothing of what's there.
fn bad_filter() -> Refusal {
    Refusal::new("bad_filter", "One of the filters can't narrow this overview.", "Clear the filters, then pick a bar again.")
}

/// Whether a filter's path is only names joined by dots, as a property, a function or a link and what's past it, and
/// not a condition of its own.
fn plain_path(path: &str) -> bool {
    !path.is_empty() && path.len() <= 200 && path.split('.').all(|name| name.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_') && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
}

/// The filters of an overview on one path of one type, as the engine checked them: each value already written as
/// a literal of the path's kind, so a widget is narrowed to records with any of them.
struct Narrowing {
    ty: String,
    path: String,
    values: Vec<String>,
}

impl Narrowing {
    /// The condition, read from a record of the filter's type, or from one that reaches it through the link `through`.
    fn condition(&self, through: Option<&str>) -> String {
        let path = through.map_or_else(|| self.path.clone(), |link| format!("{link}.{}", self.path));
        let each: Vec<String> = self.values.iter().map(|v| format!("({path}) == {v}")).collect();
        format!("({})", each.join(" || "))
    }
}

/// A widget's `filter`, as app.yaml gives it: one path to a yes-or-no value, or a list of them.
fn filter_paths(widget: &Value) -> Vec<String> {
    match &widget["filter"] {
        Value::String(one) => vec![one.clone()],
        Value::Array(many) => many.iter().filter_map(Value::as_str).map(str::to_string).collect(),
        _ => Vec::new(),
    }
}

/// The type a widget is over: its measure's, or the one it lists.
fn widget_type(widget: &Value) -> Option<&str> {
    let kind = widget["kind"].as_str().unwrap_or_default();
    if MEASURED.contains(&kind) {
        widget["measure"].as_str().and_then(|m| m.split_once('.')).map(|(ty, _)| ty)
    } else {
        widget["type"].as_str()
    }
}

/// How wide each widget is, in twelfths. Each row is as app.yaml lays it out, before anything is left out: where a widget
/// was left out of a row, the ones left in it widen to fill it, so the layout doesn't show a gap where it was.
fn widened(declared: &[Value], shown: &[bool]) -> Vec<i64> {
    let widths: Vec<i64> = declared.iter().map(|w| w["width"].as_i64().unwrap_or_else(|| crate::dashboards::default_width(w["kind"].as_str().unwrap_or_default()) as i64)).collect();
    let mut rows: Vec<Vec<usize>> = Vec::new();
    let mut filled = 12;
    for (i, width) in widths.iter().enumerate() {
        if filled + width > 12 {
            rows.push(Vec::new());
            filled = 0;
        }
        filled += width;
        rows.last_mut().expect("a row was started").push(i);
    }
    let mut out = widths.clone();
    for row in rows {
        let whole: i64 = row.iter().map(|&i| widths[i]).sum();
        let left: Vec<usize> = row.iter().copied().filter(|&i| shown[i]).collect();
        let kept: i64 = left.iter().map(|&i| widths[i]).sum();
        if left.is_empty() || kept == whole {
            continue;
        }
        let mut given = 0;
        for &i in &left {
            out[i] = widths[i] * whole / kept;
            given += out[i];
        }
        // What rounding down left over goes to the first, so the row is filled exactly.
        out[left[0]] += whole - given;
    }
    out
}

impl<'a> Engine<'a> {
    /// The apps installed in the live model, as its publishing kept them. A model nobody published through Sepia, such as
    /// one written by hand, has none.
    ///
    /// Each comes with what the language says its types' actions mean (`sepia_schema::meaning`): how long they wait,
    /// what they finalize and the pages people outside open, as its app.yaml said them before language 0.2. What the
    /// model's own actions say, with no app, comes on one more record, whose `app` is empty and which has no screens.
    pub(crate) fn installed_apps(&mut self) -> Result<Vec<Value>, Refusal> {
        let version = self.compiled.version.clone();
        let rows = self.rows("SELECT review FROM sepia.model_releases WHERE version = $1 ORDER BY number DESC LIMIT 1", &[&version])?;
        let records = rows.first().map(|r| sepia_schema::apps::installed(&r.get::<_, Value>(0))).unwrap_or_default();
        Ok(sepia_schema::meaning::with_language(records, &self.compiled.ontology))
    }

    /// What a column or filter is, so a screen can show it from the model: its kind, what it means, an enum's values,
    /// and for a link the type it leads to.
    pub(super) fn path_shape(&self, ty: &str, path: &str) -> Value {
        let ontology = &self.compiled.ontology;
        let (at, last) = match path.rsplit_once('.') {
            Some((before, last)) => match reach(ontology, ty, before) {
                Ok(Reached::Records { ty, .. }) => (ty, last),
                _ => return json!({ "path": path }),
            },
            None => (ty.to_string(), path),
        };
        let Some(t) = ontology.object_types.get(&at) else { return json!({ "path": path }) };
        let mut shape = if let Some(p) = t.properties.get(last) {
            json!({ "kind": p.ty, "meaning": p.meaning })
        } else if let Some(f) = t.functions.get(last) {
            json!({ "kind": f.returns, "meaning": f.meaning })
        } else if let Some(l) = t.links.get(last) {
            json!({ "kind": "link", "to": l.to, "many": l.cardinality == "many", "meaning": l.meaning })
        } else {
            // An inverse: the link declared on the other type, seen from this end.
            let declared = ontology.object_types.iter().find_map(|(from, other)| other.links.values().find(|l| l.to == at && l.inverse == last).map(|l| (from, l)));
            match declared {
                Some((from, l)) => json!({ "kind": "link", "to": from, "many": l.inverse_cardinality != "one", "meaning": l.meaning }),
                None => json!({}),
            }
        };
        shape["path"] = json!(path);
        if let Some(p) = t.properties.get(last).filter(|p| p.ty == "enum") {
            shape["values"] = json!(p.values);
        }
        shape
    }

    /// Whether the reader may read everything a path reads.
    pub(super) fn may_read_path(&self, call: &Call<'_>, ty: &str, path: &str) -> bool {
        self.check(ty, path).is_ok_and(|checked| self.covers(call.actor, ty, &checked.reads))
    }

    /// Whether the reader may read a measure, written `Type.function` or `Type.count`, as `analysis` would read it.
    fn may_read_measure(&self, call: &Call<'_>, measure: &str) -> bool {
        let Some((ty, function)) = measure.split_once('.') else { return false };
        let Some(t) = self.object_type(ty).filter(|_| self.can_read_type(call.actor, ty)) else { return false };
        match t.functions.get(function) {
            Some(f) => f.over == "set" && call.actor.clearance.covers(&self.checker.member_need(ty, function)),
            None => function == "count",
        }
    }

    /// One widget of an overview as the reader may see it, or nothing if it reads anything they can't: its measures,
    /// what narrows, breaks down, places or sorts it, the type it lists and the flag it lists. A column they can't read
    /// is left out of a list of records, as it is from a table.
    fn widget_for(&self, call: &Call<'_>, widget: &Value) -> Option<Value> {
        let kind = widget["kind"].as_str().unwrap_or_default();
        if matches!(kind, "heading" | "decisions") {
            return Some(widget.clone());
        }
        let ty = widget_type(widget)?;
        if !self.can_read_type(call.actor, ty) {
            return None;
        }
        let measures = ["measure", "compare"].into_iter().filter_map(|k| widget[k].as_str());
        if MEASURED.contains(&kind) && !measures.into_iter().all(|m| self.may_read_measure(call, m)) {
            return None;
        }
        let mut paths = filter_paths(widget);
        paths.extend(["by", "dated_by", "sort"].into_iter().filter_map(|k| widget[k].as_str().map(str::to_string)));
        if !paths.iter().all(|p| self.may_read_path(call, ty, p)) {
            return None;
        }
        if let Some(rule) = widget["rule"].as_str()
            && !call.actor.clearance.covers(&self.checker.member_need(ty, rule))
        {
            return None;
        }
        let mut shown = widget.clone();
        if let Some(columns) = widget["columns"].as_array() {
            shown["columns"] = json!(columns.iter().filter_map(Value::as_str).filter(|c| self.may_read_path(call, ty, c)).map(|c| self.path_shape(ty, c)).collect::<Vec<_>>());
        }
        shown["type"] = json!(ty);
        Some(shown)
    }

    /// An overview entry as the reader may see it: the widgets they may read, widened where one was left out, and the
    /// quick actions they may run. A heading with nothing left under it goes too, and with no widget left, so does the
    /// tab.
    fn overview_for(&self, call: &Call<'_>, entry: &Value) -> Option<Value> {
        let declared: Vec<Value> = entry["widgets"].as_array().cloned().unwrap_or_default();
        let mut seen: Vec<Option<Value>> = declared.iter().map(|w| self.widget_for(call, w)).collect();
        // A heading stays only while something it heads is still there.
        for i in 0..seen.len() {
            if declared[i]["kind"] == "heading" {
                let next = declared[i + 1..].iter().position(|w| w["kind"] == "heading").map_or(declared.len(), |n| i + 1 + n);
                if seen[i + 1..next].iter().all(Option::is_none) {
                    seen[i] = None;
                }
            }
        }
        if seen.iter().zip(&declared).all(|(s, w)| s.is_none() || w["kind"] == "heading") {
            return None;
        }
        let widths = widened(&declared, &seen.iter().map(Option::is_some).collect::<Vec<_>>());
        let widgets: Vec<Value> = seen
            .into_iter()
            .zip(widths)
            .filter_map(|(w, width)| {
                w.map(|mut w| {
                    w["width"] = json!(width);
                    w
                })
            })
            .collect();
        let quick: Vec<Value> = entry["quick_actions"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter_map(|q| q.split_once('.'))
            .filter_map(|(ty, name)| self.object_type(ty).and_then(|t| t.actions.get(name)).map(|a| (ty, name, a)))
            .filter(|(ty, name, a)| a.target == "none" && self.can_read_type(call.actor, ty) && call.actor.clearance.covers(&self.run_need(ty, name)))
            .map(|(ty, name, a)| json!({ "type": ty, "name": name, "meaning": a.meaning }))
            .collect();
        let period = entry["period"].as_str().filter(|p| PERIODS.contains(p)).unwrap_or("12m");
        Some(json!({ "name": entry["name"], "label": entry["label"], "view": "overview", "period": period, "periods": PERIODS, "quick_actions": quick, "widgets": widgets }))
    }

    /// One entry of an app, as the reader may see it, or nothing if they may see none of it.
    fn entry_for(&self, call: &mut Call<'_>, app: &str, entry: &Value) -> Option<Value> {
        let name = entry["name"].as_str().unwrap_or_default();
        let view = entry["view"].as_str().unwrap_or_default();
        if view == "overview" {
            let shown = self.overview_for(call, entry);
            if shown.is_none() {
                call.withheld.push(format!("app:{app}/{name}"));
            }
            return shown;
        }
        let paths = |key: &str| entry[key].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect::<Vec<_>>();
        if view == "files" {
            let of: Vec<String> = paths("of").into_iter().filter(|ty| self.can_read_type(call.actor, ty)).collect();
            if of.is_empty() {
                call.withheld.push(format!("app:{app}/{name}"));
                return None;
            }
            return Some(json!({ "name": name, "label": entry["label"], "view": view, "of": of }));
        }
        let ty = entry["type"].as_str().unwrap_or_default();
        if !self.can_read_type(call.actor, ty) {
            call.withheld.push(format!("app:{app}/{name}"));
            return None;
        }
        let columns: Vec<Value> = paths("columns").iter().filter(|p| self.may_read_path(call, ty, p)).map(|p| self.path_shape(ty, p)).collect();
        let filters: Vec<Value> = paths("filters").iter().filter(|p| self.may_read_path(call, ty, p)).map(|p| self.path_shape(ty, p)).collect();
        let sort = entry["sort"]["by"].as_str().filter(|by| self.may_read_path(call, ty, by)).map(|by| json!({ "by": by, "descending": entry["sort"]["descending"].as_bool().unwrap_or(false) }));
        let t = self.object_type(ty)?;
        let actions: Vec<Value> = paths("actions")
            .iter()
            .filter_map(|a| t.actions.get(a.as_str()).map(|action| (a, action)))
            .filter(|(a, _)| call.actor.clearance.covers(&self.run_need(ty, a)))
            .map(|(a, action)| json!({ "name": a, "meaning": action.meaning, "makes_a_record": action.target == "none" }))
            .collect();
        let mut effective_view = view;
        let mut group_by = Value::Null;
        let mut move_action = Value::Null;
        let mut board = json!({});
        if view == "board" {
            let gb = entry["group_by"].as_str().unwrap_or_default();
            if !gb.is_empty() && self.may_read_path(call, ty, gb) {
                group_by = self.path_shape(ty, gb);
                if let Some(ma) = entry["move_action"].as_str()
                    && let Some(action) = t.actions.get(ma)
                    && call.actor.clearance.covers(&self.run_need(ty, ma))
                {
                    let eyes = Self::eyes_of(t, ma);
                    let param = if action.params.contains_key(gb) {
                        gb.to_string()
                    } else {
                        action
                            .params
                            .iter()
                            .find(|(_, p)| p.ty == "enum")
                            .map(|(k, _)| k.clone())
                            .unwrap_or_else(|| gb.to_string())
                    };
                    // A drop proposes the move at once, unless the action asks for more than the column it goes to.
                    let form = action.params.iter().any(|(k, p)| p.required && *k != param);
                    move_action = json!({ "name": ma, "eyes": eyes, "param": param, "form": form });
                }
                // What a card and a column head show besides the columns, as far as the reader may read each.
                for key in ["since", "late", "open", "owner"] {
                    if let Some(path) = entry[key].as_str().filter(|p| self.may_read_path(call, ty, p)) {
                        board[key] = json!(path);
                    }
                }
                if let Some(sum) = entry["sum"].as_str().filter(|f| t.functions.get(*f).is_some_and(|f| f.over == "set") && call.actor.clearance.covers(&self.checker.member_need(ty, f))) {
                    board["sum"] = json!(format!("{ty}.{sum}"));
                }
            } else {
                // If the reader isn't cleared to read the board's grouping field, show a plain table instead.
                effective_view = "table";
            }
        }
        let mut out = json!({
            "name": name,
            "label": entry["label"],
            "view": effective_view,
            "type": ty,
            "columns": columns,
            "filters": filters,
            "sort": sort,
            "actions": actions,
        });
        if !group_by.is_null() {
            out["group_by"] = group_by;
        }
        if !move_action.is_null() {
            out["move_action"] = move_action;
        }
        for (key, value) in board.as_object().into_iter().flatten() {
            out[key] = value.clone();
        }
        if view == "calendar" {
            let date = entry["date"].as_str().unwrap_or_default();
            // A calendar places records by its date, so one whose date the reader can't read isn't there for them.
            if !self.may_read_path(call, ty, date) {
                call.withheld.push(format!("app:{app}/{name}"));
                return None;
            }
            out["date"] = self.path_shape(ty, date);
            for key in ["late", "open"] {
                out[key] = entry[key].as_str().filter(|p| self.may_read_path(call, ty, p)).map_or(Value::Null, |p| json!(p));
            }
            out["hours"] = json!(entry["hours"].as_bool().unwrap_or(false) && out["date"]["kind"] == "timestamp");
            // An empty part of a day opens the first action that makes a record, with the day as its date.
            out["new_action"] = out["actions"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|a| a["makes_a_record"] == true)
                .find_map(|a| {
                    let action = t.actions.get(a["name"].as_str()?)?;
                    let param = if action.params.contains_key(date) { Some(date.to_string()) } else { action.params.iter().find(|(_, p)| p.ty == out["date"]["kind"]).map(|(k, _)| k.clone()) };
                    Some(json!({ "name": a["name"], "param": param }))
                })
                .unwrap_or(Value::Null);
        }
        let quick: Vec<Value> = paths("quick_edit").iter().filter(|f| self.may_read_path(call, ty, f)).filter_map(|f| self.quick_edit(call, ty, f)).collect();
        if !quick.is_empty() {
            out["quick_edit"] = json!(quick);
        }
        if !entry["queue_mode"].is_null() && entry["queue_mode"] != false {
            let queue = &entry["queue_mode"];
            let call_path = queue["call"].as_str().filter(|p| self.may_read_path(call, ty, p));
            let log = queue["log"].as_str().filter(|a| t.actions.contains_key(*a) && call.actor.clearance.covers(&self.run_need(ty, a))).map(|a| {
                let action = &t.actions[a];
                let outcome = action.params.iter().find(|(_, p)| p.ty == "enum");
                let others = action.params.iter().any(|(k, p)| p.required && Some(k) != outcome.map(|(k, _)| k));
                json!({
                    "name": a,
                    "meaning": action.meaning,
                    "param": outcome.map(|(k, _)| k),
                    "values": outcome.map(|(_, p)| p.values.clone()).unwrap_or_default(),
                    "form": others || Self::eyes_of(t, a) > 0,
                })
            });
            out["queue_mode"] = json!({ "label": queue["label"], "call": call_path, "log": log });
        }
        Some(out)
    }

    /// How many people have to approve an action, as a screen decides whether it can run in place: none, or at least one
    /// when it depends on the record or the reader.
    pub(super) fn eyes_of(t: &sepia_ontology::model::ObjectType, action: &str) -> u32 {
        match t.security.actions.get(action).map(|s| &s.eyes) {
            Some(sepia_ontology::model::Eyes::Fixed(n)) => *n as u32,
            Some(_) => 2,
            None => 0,
        }
    }

    /// One field a table changes in place, as the reader may: the first of its own actions they may run, which
    /// parameter takes the value, the values it offers, and whether it needs its form, because it asks for more than the
    /// value or has to be approved. Nothing if they may run none.
    fn quick_edit(&self, call: &Call<'_>, ty: &str, field: &str) -> Option<Value> {
        let t = self.object_type(ty)?;
        let name = field_actions(&self.compiled.ontology, ty, field).into_iter().find(|a| call.actor.clearance.covers(&self.run_need(ty, a)))?;
        let action = &t.actions[&name];
        let param = &action.params[field];
        let others = action.params.iter().any(|(k, p)| p.required && k != field);
        let mut shape = self.path_shape(ty, field);
        if param.ty == "enum" {
            shape["values"] = json!(param.values);
        }
        shape["action"] = json!(name);
        shape["param"] = json!(field);
        shape["required"] = json!(param.required);
        shape["form"] = json!(others || Self::eyes_of(t, &name) > 0);
        Some(shape)
    }

    /// The reads a widget is made of, over the period: its measure through `analysis` (and what it's compared with, the
    /// same way), its records through `query`, its flags through `flags`, and the reader's own queue through `decisions`.
    /// `narrowed` are the conditions the overview's filters add to its own.
    fn widget_reads(widget: &Value, narrowed: &[String], now: &Value, before: &Value, months: &Value) -> Vec<(&'static str, Value)> {
        let kind = widget["kind"].as_str().unwrap_or_default();
        let filter = filter_paths(widget).into_iter().chain(narrowed.iter().cloned()).collect::<Vec<_>>().join(" && ");
        let mut args = json!({});
        if !filter.is_empty() {
            args["filter"] = json!(filter);
        }
        match kind {
            "number" | "bars" | "table" | "line" => {
                for key in ["by", "dated_by"] {
                    if let Some(v) = widget[key].as_str() {
                        args[key] = json!(v);
                    }
                }
                if kind == "line" {
                    args["period"] = months.clone();
                    args["over_time"] = json!({ "step": "month", "from": months["from"], "to": months["to"] });
                } else if widget["dated_by"].is_string() {
                    args["period"] = now.clone();
                    if kind == "number" {
                        args["against"] = before.clone();
                    }
                }
                ["measure", "compare"]
                    .into_iter()
                    .filter_map(|k| widget[k].as_str())
                    .map(|m| {
                        let mut read = args.clone();
                        read["measure"] = json!(m);
                        ("analysis", read)
                    })
                    .collect()
            }
            "records" => {
                args["type"] = widget["type"].clone();
                args["fields"] = json!(widget["columns"].as_array().into_iter().flatten().filter_map(|c| c["path"].as_str()).collect::<Vec<_>>());
                args["limit"] = json!(widget["limit"].as_i64().unwrap_or(LISTED));
                if let Some(sort) = widget["sort"].as_str() {
                    args["sort"] = json!(sort);
                    args["descending"] = json!(widget["descending"].as_bool().unwrap_or(false));
                }
                vec![("query", args)]
            }
            "flags" => {
                let mut read = json!({ "type": widget["type"], "limit": widget["limit"].as_i64().unwrap_or(LISTED) });
                if let Some(rule) = widget["rule"].as_str() {
                    read["rule"] = json!(rule);
                }
                if !filter.is_empty() {
                    read["filter"] = json!(filter);
                }
                vec![("flags", read)]
            }
            "decisions" => vec![("decisions", json!({ "limit": widget["limit"].as_i64().unwrap_or(LISTED) }))],
            _ => Vec::new(),
        }
    }

    /// An overview's `filters`, each `{type, path, value}`, checked against the reader's clearance: a type they may
    /// read, a plain path on it they may read all of, and a value of that path's kind, or a record of its link's type
    /// they may read. The condition each stands for is written here, never taken from the screen. Filters on the same
    /// path of a type are any of their values. One that doesn't hold is refused as one that isn't there is.
    fn overview_filters(&mut self, call: &Call<'_>, args: &Value) -> Result<Vec<Narrowing>, Refusal> {
        let given = match args.get("filters") {
            None | Some(Value::Null) => return Ok(Vec::new()),
            Some(Value::Array(given)) if given.len() <= MOST_FILTERS => given,
            Some(_) => return Err(bad_filter()),
        };
        let mut out: Vec<Narrowing> = Vec::new();
        for filter in given {
            let (Some(ty), Some(path), Some(value)) = (filter["type"].as_str(), filter["path"].as_str(), filter.get("value")) else { return Err(bad_filter()) };
            if !plain_path(path) || self.object_type(ty).is_none() || !self.can_read_type(call.actor, ty) || !self.may_read_path(call, ty, path) {
                return Err(bad_filter());
            }
            let kind = self.check(ty, path).map_err(|_| bad_filter())?.ty;
            let fits = match (&kind, value) {
                (Ty::Enum(values), Value::String(v)) => values.contains(v),
                (Ty::Date, Value::String(v)) => v.len() == 10 && v.chars().enumerate().all(|(i, c)| if i == 4 || i == 7 { c == '-' } else { c.is_ascii_digit() }),
                (Ty::Rec(to), Value::String(v)) => v.split_once('/').is_some_and(|(t, id)| t == to && !id.is_empty()),
                _ => true,
            };
            let literal = super::analysis::literal(value, &kind).filter(|_| fits).ok_or_else(bad_filter)?;
            // A record the reader can't read isn't one to narrow by: how many of theirs link to it would say it's there.
            if matches!(kind, Ty::Rec(_)) && self.names_hidden_record(call, &json!({ "filter": literal }))? {
                return Err(bad_filter());
            }
            match out.iter_mut().find(|n| n.ty == ty && n.path == path) {
                Some(same) if !same.values.contains(&literal) => same.values.push(literal),
                Some(_) => {}
                None => out.push(Narrowing { ty: ty.to_string(), path: path.to_string(), values: vec![literal] }),
            }
        }
        Ok(out)
    }

    /// The conditions an overview's filters narrow one of its widgets by: each filter on the widget's own type, and each on
    /// a type it reaches through a `one` link, read through the first such link the reader may read all of the filter
    /// through. A breakdown by the filter's own path isn't narrowed by it, so the chart it was picked on keeps every bar.
    /// The reader's queue of decisions is over no type, so nothing narrows it.
    fn narrowed_by(&self, call: &Call<'_>, widget: &Value, filters: &[Narrowing]) -> Vec<String> {
        let (Some(ty), false) = (widget["type"].as_str(), widget["kind"] == "decisions" || widget["kind"] == "heading") else { return Vec::new() };
        let Some(t) = self.object_type(ty) else { return Vec::new() };
        filters
            .iter()
            .filter_map(|f| {
                if f.ty == ty {
                    return (widget["by"].as_str() != Some(f.path.as_str())).then(|| f.condition(None));
                }
                t.links
                    .iter()
                    .filter(|(_, l)| l.to == f.ty && l.cardinality == "one")
                    .map(|(name, _)| name)
                    .find(|name| self.may_read_path(call, ty, &format!("{name}.{}", f.path)))
                    .map(|name| f.condition(Some(name)))
            })
            .collect()
    }

    /// `overview`: one app's overview tab, its widgets each read now at the reader's clearance over `period` (6m, 12m or
    /// 24m; the tab's own when not given). A widget whose read is refused says why on its own, and the rest still read.
    /// With `filters`, each widget they reach is read narrowed by them, and says so with `filtered`; `narrowed`
    /// gives each filtered type's records as a set, for Explore.
    pub(super) fn overview(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        let app = string_arg(args, "app")?;
        let entry = string_arg(args, "entry")?;
        let missing = || Refusal::new("not_found", "There's no such overview that you can open.", "Pick one of the app's tabs.");
        let installed = self.installed_apps()?.into_iter().find(|a| a["app"] == app).ok_or_else(missing)?;
        let declared = installed["entries"].as_array().into_iter().flatten().find(|e| e["name"] == entry && e["view"] == "overview").cloned().ok_or_else(missing)?;
        let Some(mut shown) = self.overview_for(call, &declared) else {
            call.withheld.push(format!("app:{app}/{entry}"));
            return Err(missing());
        };
        let period = match optional_string(args, "period") {
            Some(p) if PERIODS.contains(&p) => p.to_string(),
            Some(p) => return Err(Refusal::new("bad_period", format!("`{p}` isn't a period an overview is read over."), format!("Name one of {}.", PERIODS.join(", ")))),
            None => shown["period"].as_str().unwrap_or("12m").to_string(),
        };
        let filters = self.overview_filters(call, args)?;
        let months: i64 = period.trim_end_matches('m').parse().unwrap_or(12);
        let (now, before, over) = last_months(months, self.today()?);
        for widget in shown["widgets"].as_array_mut().into_iter().flatten() {
            let narrowed = self.narrowed_by(call, widget, &filters);
            if !narrowed.is_empty() {
                widget["filtered"] = json!(true);
            }
            let mut results = Vec::new();
            for (tool, read) in Self::widget_reads(widget, &narrowed, &now, &before, &over) {
                let result = match tool {
                    "analysis" => self.analysis(call, &read),
                    "query" => self.query(call, &read),
                    "flags" => self.list_flags(call, &read),
                    _ => self.decisions(call, &read),
                };
                results.push(result.unwrap_or_else(|refused| json!({ "error": refused.code, "message": refused.message, "fix": refused.fix })));
            }
            let mut results = results.into_iter();
            if let Some(first) = results.next() {
                widget["result"] = first;
            }
            if let Some(compared) = results.next() {
                widget["compared"] = compared;
            }
        }
        // A measure the reader turned out not to be cleared for is withheld whole, as `analysis` withholds it: such a
        // widget isn't there either.
        if let Some(widgets) = shown["widgets"].as_array_mut() {
            widgets.retain(|w| w["result"]["withheld"] != true && w["compared"]["withheld"] != true);
        }
        shown["period"] = json!(period);
        shown["span"] = now;
        if !filters.is_empty() {
            // Each filtered type's records, as Explore reads a set: every filter on it at once.
            let mut narrowed: Vec<Value> = Vec::new();
            for f in &filters {
                match narrowed.iter_mut().find(|n| n["type"] == f.ty.as_str()) {
                    Some(n) => n["set"] = json!(format!("{} && {}", n["set"].as_str().unwrap_or_default(), f.condition(None))),
                    None => narrowed.push(json!({ "type": f.ty, "set": f.condition(None) })),
                }
            }
            shown["narrowed"] = json!(narrowed);
        }
        Ok(shown)
    }

    /// `apps`: the apps installed in the live model, each with its entries at the reader's clearance. `app` picks one.
    pub(super) fn apps(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        let wanted = optional_string(args, "app");
        let mut out = Vec::new();
        // A `backups` tab is for whoever may manage sources, as everything Backups shows is.
        let actor = call.actor.clone();
        let backups_for_them = crate::manager::may_source(self, &actor);
        for app in self.installed_apps()? {
            let id = app["app"].as_str().unwrap_or_default().to_string();
            // What the model's own actions mean comes without an app, and has no screens to show.
            if id == sepia_schema::meaning::MODEL || wanted.is_some_and(|w| w != id) {
                continue;
            }
            let entries: Vec<Value> = app["entries"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|e| if e["view"] == "backups" { backups_for_them.then(|| json!({ "name": e["name"], "label": e["label"], "view": "backups" })) } else { self.entry_for(call, &id, e) })
                .collect();
            if entries.is_empty() {
                call.withheld.push(format!("app:{id}"));
                continue;
            }
            let types: Map<String, Value> = app["types"].as_object().into_iter().flatten().filter(|(_, ty)| ty.as_str().is_some_and(|ty| self.can_read_type(call.actor, ty))).map(|(k, v)| (k.clone(), v.clone())).collect();
            let agents: Vec<Value> = app["agents"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|agent| {
                    let handles: Vec<&str> = agent["handles"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
                    !handles.is_empty()
                        && handles.iter().all(|h| h.split_once('.').is_some_and(|(ty, rule)| self.can_read_type(call.actor, ty) && call.actor.clearance.covers(&self.checker.member_need(ty, rule))))
                })
                .cloned()
                .collect();
            // The types whose finalized records this app lets the reader's firm send for signing.
            let signs: Vec<Value> = app["public"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|p| p["kind"] == "sign")
                .filter_map(|p| p["type"].as_str())
                .filter(|ty| self.can_read_type(call.actor, ty))
                .map(|ty| json!(ty))
                .collect();
            out.push(json!({
                "app": id,
                "name": app["name"],
                "icon": app["icon"],
                "version": app["version"],
                "summary": app["summary"],
                "types": types,
                "entries": entries,
                "suggested_agents": agents,
                "signs": signs,
            }));
        }
        if let Some(w) = wanted
            && out.is_empty()
        {
            return Err(Refusal::new("not_found", format!("There's no app `{w}` you can open."), "Pick one of the apps the rail shows you."));
        }
        Ok(json!({ "apps": out }))
    }
}

/// The tools this answers, as the toolkit lists and runs them (see `crate::tools::Tool`).
pub(crate) const TOOLS: &[Tool] = &[
    Tool::unlisted("apps", |e, c, a| e.apps(c, a)),
    Tool::unlisted("overview", |e, c, a| e.overview(c, a)),
];

#[cfg(test)]
mod tests {
    use super::widened;
    use serde_json::{Value, json};

    fn widgets(widths: &[i64]) -> Vec<Value> {
        widths.iter().map(|w| json!({ "kind": "number", "width": w })).collect()
    }

    /// A widget left out leaves no gap. The others in its row widen to fill it, and other rows stay
    /// as app.yaml laid them out.
    #[test]
    fn the_widgets_left_in_a_row_widen_to_fill_it() {
        let laid = widgets(&[3, 3, 3, 3, 6, 6, 6, 6]);
        assert_eq!(widened(&laid, &[true; 8]), [3, 3, 3, 3, 6, 6, 6, 6]);
        assert_eq!(widened(&laid, &[true, true, false, true, true, true, false, true]), [4, 4, 3, 4, 6, 6, 6, 12]);
        let thirds = widgets(&[4, 4, 4]);
        assert_eq!(widened(&thirds, &[true, false, true]), [6, 4, 6]);
        // Rounding down leaves a column over, which the first takes, so the row is as wide as it was.
        let uneven = widgets(&[3, 4, 4]);
        assert_eq!(widened(&uneven, &[false, true, true]), [3, 6, 5]);
        let mixed = widgets(&[3, 6, 3]);
        assert_eq!(widened(&mixed, &[false, true, true]), [3, 8, 4]);
        // A row that wasn't full stays as wide as it was, and a widget too wide for what's left starts a new row.
        let short = widgets(&[6, 3, 6]);
        assert_eq!(widened(&short, &[true, false, true]), [9, 3, 6]);
        // A width app.yaml leaves out is a board's default for its kind.
        let defaulted = vec![json!({ "kind": "number" }), json!({ "kind": "bars" }), json!({ "kind": "number" })];
        assert_eq!(widened(&defaulted, &[true, true, false]), [4, 8, 3]);
    }
}
