//! Inline child grids: a record's parts, such as an invoice's lines or a project's tasks, as a grid on
//! its dossier and in the dialog that makes it. Nothing here knows any kind of record or any business: a pack names its
//! own types, links and actions, and these are only the shape and the checks.
//!
//! A pack declares a grid in an `inline_parts` block of `app.yaml`, which Sepia reads itself, as it does `documents`:
//!
//! ```yaml
//! inline_parts:
//!   - type: Invoice
//!     link: lines                     # a link to many, whose records are the grid's rows
//!     columns: [name, quantity, unit, unit_price, tax_rate]
//!     sort: position                  # the rows' order, by one of their properties
//!     add_action: add_line            # the parent's action that makes a row
//!     edit_action: edit               # the row's own action that changes it
//!     remove_action: remove_line      # the parent's action that takes a row off it, or the row's own
//!     total: [quantity, unit_price]   # each row's total is these multiplied, and the grid adds them up
//! ```
//!
//! `remove_action` is the parent's action that takes the row as its one parameter of the row's type, such as one that
//! unlinks it, or the row's own action with the values it's run with: `{ action: set_state, params: { state: dropped } }`.
//! A row that already has those values is taken as removed, and isn't a row of the grid.
//!
//! A part a `documents` entry names that has no `inline_parts` entry gets a grid too, found from the model: its columns
//! are the parameters of the parent's action that makes it, its edit is the row's `edit`, and its remove is the
//! parent's action that unlinks it, if there's one.
//!
//! Each change a grid makes is its own action, run as the person through the guard, which checks it as any run: who
//! may run it, whether its record is frozen, and whether it's allowed now. Each is a line on the audit log.

use crate::apps::{Reached, reach};
use sepia_ontology::model::{Effect, Ontology};
use serde_json::{Map, Value, json};
use serde_norway::Value as Yaml;

/// What an `inline_parts` entry may have.
pub const PART_KEYS: [&str; 9] = ["type", "link", "label", "columns", "sort", "add_action", "edit_action", "remove_action", "total"];
/// The kinds of value a grid's total multiplies.
pub const NUMBERS: [&str; 3] = ["integer", "decimal", "money"];
/// The most columns a grid may have.
pub const MOST_COLUMNS: usize = 12;

/// How a row comes off its parent.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Remove {
    pub action: String,
    /// What it's run with, beside the row, such as `{ state: dropped }`.
    pub params: Map<String, Value>,
}

/// One grid, as an installed app declares it or as it's found from a document's parts.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Part {
    pub app: String,
    pub ty: String,
    pub link: String,
    pub label: Option<String>,
    pub columns: Vec<String>,
    pub sort: Option<String>,
    pub add_action: Option<String>,
    pub edit_action: Option<String>,
    pub remove: Option<Remove>,
    pub total: Vec<String>,
    /// Whether app.yaml declares it, rather than it being found from `documents`.
    pub declared: bool,
}

fn get<'y>(y: &'y Yaml, key: &str) -> Option<&'y Yaml> {
    y.as_mapping().and_then(|m| m.get(key))
}

fn texts(v: &Value) -> Vec<String> {
    v.as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect()
}

fn remove_of(v: &Value) -> Option<Remove> {
    match v {
        Value::String(action) => Some(Remove { action: action.clone(), params: Map::new() }),
        Value::Object(o) => Some(Remove { action: o.get("action")?.as_str()?.to_string(), params: o.get("params").and_then(Value::as_object).cloned().unwrap_or_default() }),
        _ => None,
    }
}

/// The type a link of a type leads to, and the name of the link back, if it's a link to many records.
pub fn child_of(ont: &Ontology, ty: &str, link: &str) -> Option<(String, String)> {
    if link.contains('.') {
        return None;
    }
    let Ok(Reached::Records { ty: child, many: true }) = reach(ont, ty, link) else { return None };
    let back = if let Some(declared) = ont.object_types.get(ty).and_then(|t| t.links.get(link)) {
        declared.inverse.clone()
    } else {
        ont.object_types.get(&child)?.links.iter().find(|(_, l)| l.to == ty && l.inverse == link).map(|(name, _)| name.clone())?
    };
    Some((child, back))
}

/// Whether an action of the parent makes a record of the child, linked back to the parent.
fn makes_child(ont: &Ontology, ty: &str, action: &str, child: &str, back: &str) -> bool {
    ont.object_types.get(ty).and_then(|t| t.actions.get(action)).is_some_and(|a| {
        a.target != "none" && a.effects.iter().any(|e| matches!(e, Effect::Create { ty: made, link, .. } if made == child && link.get(back).is_some_and(|v| v.trim() == "this")))
    })
}

/// The parameter of a parent's action that names a row, where the action takes one of the row's type.
pub fn row_param(ont: &Ontology, ty: &str, action: &str, child: &str) -> Option<String> {
    let a = ont.object_types.get(ty)?.actions.get(action)?;
    let mut of_child = a.params.iter().filter(|(_, p)| p.ty == child);
    let (name, _) = of_child.next()?;
    of_child.next().is_none().then(|| name.clone())
}

/// A grid found from a document's part: the parent's action that makes the row gives its columns, the row's `edit`
/// changes it, and the parent's action that unlinks or deletes it, if there is one, takes it off.
fn discovered(ont: &Ontology, app: &str, ty: &str, link: &str) -> Option<Part> {
    let (child, back) = child_of(ont, ty, link)?;
    let t = ont.object_types.get(ty)?;
    let c = ont.object_types.get(&child)?;
    let (add, action) = t.actions.iter().find(|(name, _)| makes_child(ont, ty, name, &child, &back))?;
    let columns: Vec<String> = action.params.keys().filter(|p| c.properties.contains_key(*p)).take(MOST_COLUMNS).cloned().collect();
    if columns.is_empty() {
        return None;
    }
    let edit = c.actions.get("edit").filter(|a| a.target != "none").map(|_| "edit".to_string());
    let remove = t
        .actions
        .iter()
        .find(|(name, a)| {
            let row = row_param(ont, ty, name, &child);
            a.target != "none"
                && row.is_some()
                && a.effects.iter().any(|e| match e {
                    Effect::Unlink(links) => links.contains_key(link),
                    // Since language 0.2 a row can be deleted, kept in its history, rather than only unlinked.
                    Effect::Delete(what) => row.as_deref().is_some_and(|r| what.trim() == format!("params.{r}")),
                    _ => false,
                })
        })
        .map(|(name, _)| Remove { action: name.clone(), params: Map::new() });
    Some(Part { app: app.to_string(), ty: ty.to_string(), link: link.to_string(), columns, add_action: Some(add.clone()), edit_action: edit, remove, ..Default::default() })
}

/// The grids an installed app declares, as its install recorded them, under the names its types took.
pub fn declared(record: &Value) -> Vec<Part> {
    let app = record["app"].as_str().unwrap_or_default();
    record["inline_parts"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|p| Part {
            app: app.to_string(),
            ty: p["type"].as_str().unwrap_or_default().to_string(),
            link: p["link"].as_str().unwrap_or_default().to_string(),
            label: p["label"].as_str().map(str::to_string),
            columns: texts(&p["columns"]),
            sort: p["sort"].as_str().map(str::to_string),
            add_action: p["add_action"].as_str().map(str::to_string),
            edit_action: p["edit_action"].as_str().map(str::to_string),
            remove: remove_of(&p["remove_action"]),
            total: texts(&p["total"]),
            declared: true,
        })
        .collect()
}

/// Every grid the installed apps give: those they declare, and one for each part of a document none declares.
pub fn parts(apps: &[Value], ont: &Ontology) -> Vec<Part> {
    let mut out: Vec<Part> = apps.iter().flat_map(declared).collect();
    for spec in crate::documents::specs(apps) {
        for link in &spec.parts {
            if out.iter().any(|p| p.ty == spec.ty && &p.link == link) {
                continue;
            }
            if let Some(found) = discovered(ont, &spec.app, &spec.ty, link) {
                out.push(found);
            }
        }
    }
    out
}

/// The grids of one type.
pub fn parts_of(apps: &[Value], ont: &Ontology, ty: &str) -> Vec<Part> {
    parts(apps, ont).into_iter().filter(|p| p.ty == ty).collect()
}

/// What's wrong with the shape of an app.yaml's `inline_parts`, whatever model it goes into.
pub fn check_shape(app: &Yaml) -> Vec<String> {
    let mut problems = Vec::new();
    let Some(block) = get(app, "inline_parts") else { return problems };
    let Some(list) = block.as_sequence() else {
        return vec!["app.yaml's `inline_parts` isn't a list. Give one entry for each grid, with its `type` and `link`.".to_string()];
    };
    for (i, p) in list.iter().enumerate() {
        let called = match (get(p, "type").and_then(Yaml::as_str), get(p, "link").and_then(Yaml::as_str)) {
            (Some(t), Some(l)) => format!("the grid `{t}.{l}`"),
            _ => format!("grid {}", i + 1),
        };
        for key in p.as_mapping().into_iter().flatten().filter_map(|(k, _)| k.as_str()) {
            if !PART_KEYS.contains(&key) {
                problems.push(format!("In app.yaml, {called} has `{key}`, which a grid doesn't have. It may have {}.", PART_KEYS.join(", ")));
            }
        }
        for key in ["type", "link", "add_action"] {
            if get(p, key).and_then(Yaml::as_str).is_none_or(|v| v.trim().is_empty()) {
                problems.push(format!("In app.yaml, {called} has no `{key}`. Give the parent's type, the link to its rows, and the parent's action that adds one."));
            }
        }
        let columns = get(p, "columns").and_then(Yaml::as_sequence);
        if columns.is_none_or(|c| c.is_empty() || c.iter().any(|c| c.as_str().is_none())) {
            problems.push(format!("In app.yaml, {called} has no `columns`. List the rows' properties it shows, such as `[name, quantity]`."));
        } else if columns.is_some_and(|c| c.len() > MOST_COLUMNS) {
            problems.push(format!("In app.yaml, {called} has more than {MOST_COLUMNS} columns. Keep the ones people type into."));
        }
        if let Some(total) = get(p, "total")
            && total.as_sequence().is_none_or(|t| t.is_empty() || t.iter().any(|c| c.as_str().is_none()))
        {
            problems.push(format!("In app.yaml, {called}'s `total` isn't a list of columns. Give the columns each row's total multiplies, such as `[quantity, unit_price]`."));
        }
        if let Some(remove) = get(p, "remove_action") {
            let named = remove.as_str().or_else(|| get(remove, "action").and_then(Yaml::as_str));
            let extra = remove.as_mapping().into_iter().flatten().filter_map(|(k, _)| k.as_str()).any(|k| k != "action" && k != "params");
            if named.is_none_or(|n| n.trim().is_empty()) || extra || get(remove, "params").is_some_and(|p| p.as_mapping().is_none()) {
                problems.push(format!("In app.yaml, {called}'s `remove_action` is neither an action's name nor `{{ action, params }}`. Write it as `remove_line`, or as `{{ action: set_state, params: {{ state: dropped }} }}`."));
            }
        }
    }
    problems
}

/// Checks what an install recorded of an app's grids against the model it goes into: the link has to lead to many
/// records, each column and the sort has to be the rows' own, and each action has to be the parent's or the row's as
/// its place says, taking what the grid gives it. Each problem says how to fix it.
pub fn check(record: &Value, ont: &Ontology) -> Vec<String> {
    let mut problems = Vec::new();
    for part in declared(record) {
        let (ty, link) = (&part.ty, &part.link);
        let called = format!("The grid `{ty}.{link}`");
        let Some(t) = ont.object_types.get(ty) else {
            problems.push(format!("{called} is on a type the model doesn't have. Name a type the app adds, in `type`."));
            continue;
        };
        let Some((child, back)) = child_of(ont, ty, link) else {
            problems.push(format!("{called} lists `{link}`, which isn't a link from {ty} to many records. Name one, such as its lines."));
            continue;
        };
        let c = &ont.object_types[&child];
        for column in &part.columns {
            if !c.properties.contains_key(column) && !c.functions.get(column).is_some_and(|f| f.over != "set") {
                problems.push(format!("{called} has the column `{column}`, which {child} doesn't have as a property or function. Name one of {child}'s own."));
            }
        }
        if let Some(sort) = &part.sort
            && !c.properties.contains_key(sort)
        {
            problems.push(format!("{called} is sorted by `{sort}`, which {child} doesn't have as a property. Name one, such as `position`."));
        }
        for column in &part.total {
            let kind = c.properties.get(column).map(|p| p.ty.as_str()).or_else(|| c.functions.get(column).map(|f| f.returns.as_str()));
            if !part.columns.contains(column) || !kind.is_some_and(|k| NUMBERS.contains(&k)) {
                problems.push(format!("{called}'s total multiplies `{column}`, which isn't one of its number or money columns. Name columns it shows."));
            }
        }
        if part.total.iter().filter(|col| c.properties.get(*col).is_some_and(|p| p.ty == "money")).count() > 1 {
            problems.push(format!("{called}'s total multiplies two amounts of money. Give one, and its quantities."));
        }
        let settable = |name: &str| c.properties.contains_key(name);
        match part.add_action.as_deref() {
            Some(add) if makes_child(ont, ty, add, &child, &back) => {
                for (name, p) in &t.actions[add].params {
                    if p.required && !part.columns.contains(name) {
                        problems.push(format!("{called} adds rows with `{add}`, which needs `{name}`, and the grid has no column of that name. Add `{name}` to `columns`."));
                    }
                }
            }
            Some(add) => problems.push(format!("{called} adds rows with `{add}`, which isn't an action of {ty} that makes a {child} linked to it. Name the action that does, such as `add_line`.")),
            None => {}
        }
        if let Some(edit) = &part.edit_action {
            match c.actions.get(edit).filter(|a| a.target != "none") {
                Some(a) => {
                    for (name, p) in &a.params {
                        if p.required && !part.columns.contains(name) {
                            problems.push(format!("{called} changes rows with `{edit}`, which needs `{name}`, and the grid has no column of that name. Add it, or make it optional."));
                        }
                    }
                    if !a.params.keys().any(|k| part.columns.contains(k) && settable(k)) {
                        problems.push(format!("{called} changes rows with `{edit}`, which takes none of its columns. Name an action whose parameters are named for them."));
                    }
                }
                None => problems.push(format!("{called} changes rows with `{edit}`, which {child} doesn't have as an action on a record. Name {child}'s own, such as `edit`.")),
            }
        }
        if let Some(remove) = &part.remove {
            let on_child = c.actions.get(&remove.action).filter(|a| a.target != "none");
            let on_parent = t.actions.get(&remove.action).filter(|a| a.target != "none" && row_param(ont, ty, &remove.action, &child).is_some());
            match (on_child, on_parent) {
                (Some(a), _) | (None, Some(a)) => {
                    for (name, value) in &remove.params {
                        match a.params.get(name) {
                            Some(p) if !p.values.is_empty() && !value.as_str().is_some_and(|v| p.values.iter().any(|x| x == v)) => {
                                problems.push(format!("{called} removes a row with `{}` given `{name}: {value}`, which isn't one of its values. Use one of {}.", remove.action, p.values.join(", ")));
                            }
                            Some(_) => {}
                            None => problems.push(format!("{called} removes a row with `{}` given `{name}`, which it doesn't take. Give only its parameters.", remove.action)),
                        }
                    }
                    let row = if on_child.is_some() { None } else { row_param(ont, ty, &remove.action, &child) };
                    for (name, p) in &a.params {
                        if p.required && !remove.params.contains_key(name) && row.as_deref() != Some(name.as_str()) {
                            problems.push(format!("{called} removes a row with `{}`, which needs `{name}`. Give it in `params`.", remove.action));
                        }
                    }
                }
                (None, None) => problems.push(format!(
                    "{called} removes a row with `{}`, which is neither {child}'s own action nor one of {ty}'s that takes one {child}. Add an action that unlinks it, or give the row's own with its values.",
                    remove.action
                )),
            }
        }
    }
    let mut seen = std::collections::BTreeSet::new();
    for part in declared(record) {
        if !seen.insert((part.ty.clone(), part.link.clone())) {
            problems.push(format!("app.yaml has two grids of `{}.{}`. Give each link one.", part.ty, part.link));
        }
    }
    problems
}

/// A grid as a screen or a test may read it, before anyone's clearance is applied.
pub fn outline(part: &Part) -> Value {
    json!({ "type": part.ty, "link": part.link, "columns": part.columns, "add_action": part.add_action, "edit_action": part.edit_action, "remove_action": part.remove.as_ref().map(|r| json!({ "action": r.action, "params": r.params })), "total": part.total, "declared": part.declared })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_inline_parts_block_with_a_wrong_shape_says_what_to_fix() {
        let app: Yaml = serde_norway::from_str("inline_parts:\n  - type: Invoice\n    columns: []\n    extra: 1\n    total: quantity\n    remove_action: { action: drop, when: x }\n").unwrap();
        let problems = check_shape(&app).join("\n");
        for said in ["has no `link`", "has no `add_action`", "has no `columns`", "has `extra`", "`total` isn't a list", "`remove_action` is neither"] {
            assert!(problems.contains(said), "{said} isn't said: {problems}");
        }
        let fine: Yaml = serde_norway::from_str("inline_parts:\n  - { type: Project, link: tasks, columns: [name], add_action: add_task, remove_action: { action: set_state, params: { state: dropped } } }\n").unwrap();
        assert_eq!(check_shape(&fine), Vec::<String>::new());
    }

    #[test]
    fn a_remove_action_is_a_name_or_an_action_with_its_values() {
        assert_eq!(remove_of(&json!("remove_line")), Some(Remove { action: "remove_line".into(), params: Map::new() }));
        let dropped = remove_of(&json!({ "action": "set_state", "params": { "state": "dropped" } })).unwrap();
        assert_eq!((dropped.action.as_str(), &dropped.params["state"]), ("set_state", &json!("dropped")));
        assert_eq!(remove_of(&json!(3)), None);
    }
}
