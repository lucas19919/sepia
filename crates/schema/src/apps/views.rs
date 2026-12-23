//! What an app's screens read: its views checked against the model they go into, the paths a column follows, the
//! types the standard interfaces fit, and an installed app's views as its settings edit them.

use super::{MEASURED, check_shape, get, strings};
use sepia_ontology::model::Ontology;
use serde_json::{Value, json};
use serde_norway::Value as Yaml;
use std::collections::BTreeMap;

/// The states a thread's `state` has to offer, as the worker sets them: the standard `Threadable`'s.
pub fn thread_states() -> Vec<String> {
    sepia_ontology::load::standard().0.get("Threadable").and_then(|i| i.properties.get("state")).map(|p| p.values.clone()).unwrap_or_default()
}

/// What a type is missing to be one of the language's standard interfaces, such as `Threadable`, each said with its
/// fix. A thread's records are written by the mailbox and a file's by the file store under the interface's own names,
/// so its members have to be called as the interface calls them. In a `0.2` model the type says it implements it too.
/// Empty when it is one.
pub fn interface_problems(ont: &Ontology, ty: &str, interface: &str) -> Vec<String> {
    let Some(t) = ont.object_types.get(ty) else {
        return vec![format!("there's no type `{ty}`")];
    };
    let Some(standard) = sepia_ontology::load::standard().0.get(interface) else {
        return vec![format!("`{interface}` isn't one of the language's standard interfaces")];
    };
    let mut problems = Vec::new();
    for (name, p) in &standard.properties {
        match t.properties.get(name) {
            Some(have) if have.ty == p.ty => {
                for value in &p.values {
                    if !have.values.contains(value) {
                        problems.push(format!("{ty}'s `{name}` has no `{value}`"));
                    }
                }
            }
            Some(have) => problems.push(format!("{ty}'s `{name}` is {}, and a {interface}'s is {}", have.ty, p.ty)),
            None => problems.push(format!("{ty} has no `{name}` ({})", p.ty)),
        }
    }
    for (name, l) in &standard.links {
        let fits = t.links.get(name).is_some_and(|have| have.cardinality == l.cardinality && ont.object_types.get(&have.to).is_some_and(|to| l.to == have.to || to.implements.iter().any(|i| i.interface == l.to)));
        if !fits {
            problems.push(format!("{ty} has no `{name}` link to a {} ({})", l.to, l.cardinality));
        }
    }
    if ont.is_0_2() && problems.is_empty() && !t.implements.iter().any(|i| i.interface == interface) {
        problems.push(format!("{ty} doesn't say it's a {interface}: add `implements: [{interface}]` to it"));
    }
    problems
}

/// What a type is missing to be listed as a thread, each said with its fix. Empty when it's a thread.
pub fn thread_problems(ont: &Ontology, ty: &str) -> Vec<String> {
    interface_problems(ont, ty, "Threadable")
}

/// Whether a type is one the mailbox can file threads into.
pub fn is_a_thread(ont: &Ontology, ty: &str) -> bool {
    thread_problems(ont, ty).is_empty()
}

/// What of an installed app's `app.yaml` its settings may change: the name and icon people see, its summary, its tabs
/// and its suggested agents. What it needs and how it joined the model were settled as it installed.
const VIEW_KEYS: [&str; 6] = ["name", "icon", "summary", "version", "entries", "agents"];

/// An installed app's `app.yaml` as its settings edit it, from what its install recorded, with its types under the names
/// they were installed as.
pub fn views_of(record: &Value) -> Value {
    json!({
        "name": record["name"],
        "icon": record["icon"],
        "summary": record["summary"],
        "version": record["version"],
        "entries": record["entries"],
        "agents": if record["agents"].is_null() { json!([]) } else { record["agents"].clone() },
    })
}

/// An installed app's record with the views given in place of its own, checked against the live model as an install
/// checks them. Every problem says which view and how to fix it.
pub fn edit_views(record: &Value, given: &Yaml, ont: &Ontology) -> Result<Value, Vec<String>> {
    let Some(top) = given.as_mapping() else {
        return Err(vec!["The app's views aren't a map. Give its `name`, `icon` and `entries`, as app.yaml has them.".to_string()]);
    };
    let mut problems = Vec::new();
    for key in top.keys().filter_map(Yaml::as_str) {
        if !VIEW_KEYS.contains(&key) {
            problems.push(format!("`{key}` is settled when an app installs, so its settings can't change it. Take `{key}` out, and change {}.", VIEW_KEYS.join(", ")));
        }
    }
    problems.extend(check_views(given, ont));
    if !problems.is_empty() {
        return Err(problems);
    }
    let json_of = |key: &str| serde_json::to_value(get(given, key)).unwrap_or(Value::Null);
    let mut after = record.clone();
    for key in ["name", "icon", "entries"] {
        after[key] = json_of(key);
    }
    after["summary"] = if get(given, "summary").is_some() { json_of("summary") } else { record["summary"].clone() };
    after["agents"] = if get(given, "agents").is_some() { json_of("agents") } else { json!([]) };
    Ok(after)
}

/// What an edit of an app's tabs changes, in words, for its change's summary: each tab added, taken out or moved, its
/// view switched, and its columns added or hidden.
pub fn view_changes(before: &Value, after: &Value) -> Vec<String> {
    let names = |v: &Value| v["entries"].as_array().into_iter().flatten().filter_map(|e| e["name"].as_str().map(str::to_string)).collect::<Vec<_>>();
    let entry = |v: &Value, name: &str| v["entries"].as_array().into_iter().flatten().find(|e| e["name"] == name).cloned().unwrap_or(Value::Null);
    let strings_of = |v: &Value| v.as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect::<Vec<_>>();
    let (was, now) = (names(before), names(after));
    let mut said = Vec::new();
    if before["name"] != after["name"] {
        said.push(format!("renames the app {}", after["name"].as_str().unwrap_or_default()));
    }
    for name in now.iter().filter(|n| !was.contains(n)) {
        said.push(format!("adds the tab `{name}`"));
    }
    for name in was.iter().filter(|n| !now.contains(n)) {
        said.push(format!("takes out the tab `{name}`"));
    }
    let kept_was: Vec<&String> = was.iter().filter(|n| now.contains(n)).collect();
    let kept_now: Vec<&String> = now.iter().filter(|n| was.contains(n)).collect();
    if kept_was != kept_now {
        said.push(format!("puts the tabs in the order {}", now.join(", ")));
    }
    for name in now.iter().filter(|n| was.contains(n)) {
        let (b, a) = (entry(before, name), entry(after, name));
        if b["view"] != a["view"] {
            said.push(format!("shows `{name}` as a {}", a["view"].as_str().unwrap_or_default()));
        }
        if b["label"] != a["label"] {
            said.push(format!("calls `{name}` {}", a["label"].as_str().unwrap_or_default()));
        }
        let (bc, ac) = (strings_of(&b["columns"]), strings_of(&a["columns"]));
        let added: Vec<&String> = ac.iter().filter(|c| !bc.contains(c)).collect();
        let hidden: Vec<&String> = bc.iter().filter(|c| !ac.contains(c)).collect();
        if !added.is_empty() {
            said.push(format!("adds {} to `{name}`", added.iter().map(|c| format!("`{c}`")).collect::<Vec<_>>().join(", ")));
        }
        if !hidden.is_empty() {
            said.push(format!("hides {} in `{name}`", hidden.iter().map(|c| format!("`{c}`")).collect::<Vec<_>>().join(", ")));
        }
        if added.is_empty() && hidden.is_empty() && bc != ac {
            said.push(format!("reorders the columns of `{name}`"));
        }
        if a != b && said.iter().all(|s| !s.contains(&format!("`{name}`"))) {
            said.push(format!("changes `{name}`"));
        }
    }
    if said.is_empty() && before != after {
        said.push("changes the app's settings".to_string());
    }
    said
}

/// A widget's `filter`: one path to a yes-or-no value, or a list of them that all have to hold.
fn filter_paths(widget: &Yaml) -> Vec<String> {
    match get(widget, "filter") {
        Some(Yaml::String(one)) => vec![one.clone()],
        other => strings(other),
    }
}

/// What's wrong with an overview's widgets and quick actions against the model it's going into: every measure, path,
/// type, rule and action has to be there, and each path has to give what its place needs.
fn overview_problems(entry: &Yaml, ont: &Ontology) -> Vec<String> {
    let mut problems = Vec::new();
    let name = get(entry, "name").and_then(Yaml::as_str).unwrap_or_default();
    for (i, widget) in get(entry, "widgets").and_then(Yaml::as_sequence).into_iter().flatten().enumerate() {
        let which = format!("Widget {} of the view `{name}`", i + 1);
        let kind = get(widget, "kind").and_then(Yaml::as_str).unwrap_or_default();
        let text = |key: &str| get(widget, key).and_then(Yaml::as_str).map(str::to_string);
        // The type it's over: its measure's, or the one it lists.
        let ty = if MEASURED.contains(&kind) {
            let measure = text("measure").unwrap_or_default();
            match measure_problem(ont, &measure) {
                Ok(ty) => ty,
                Err(why) => {
                    problems.push(format!("{which} reads the measure `{measure}`, but {why}. Name one of the model's measures, written `Type.function`, or `Type.count`."));
                    continue;
                }
            }
        } else if matches!(kind, "records" | "flags") {
            let ty = text("type").unwrap_or_default();
            if !ont.object_types.contains_key(&ty) {
                problems.push(format!("{which} lists `{ty}`, which the model doesn't have. Name a type the app adds or the model has, in its `type`."));
                continue;
            }
            ty
        } else {
            continue;
        };
        if let Some(compare) = text("compare") {
            match measure_problem(ont, &compare) {
                Ok(other) if other == ty => {}
                Ok(other) => problems.push(format!("{which} compares `{compare}`, a measure of {other}, with one of {ty}. Compare a measure of {ty}.")),
                Err(why) => problems.push(format!("{which} compares `{compare}`, but {why}. Name one of {ty}'s measures.")),
            }
        }
        for path in filter_paths(widget) {
            match reach(ont, &ty, &path) {
                Ok(Reached::Value(kind)) if kind == "boolean" => {}
                Ok(_) => problems.push(format!("{which} is narrowed by `{path}`, which isn't yes or no. Narrow it by one of {ty}'s yes-or-no properties or functions.")),
                Err(why) => problems.push(format!("{which} is narrowed by `{path}`, but {why}. Name one of {ty}'s yes-or-no properties or functions.")),
            }
        }
        if let Some(by) = text("by") {
            match reach(ont, &ty, &by) {
                Ok(Reached::Records { many: true, .. }) => problems.push(format!("{which} is broken down by `{by}`, which is a list. Break it down by one value or record for each of {ty}'s records.")),
                Ok(_) => {}
                Err(why) => problems.push(format!("{which} is broken down by `{by}`, but {why}. Name one of {ty}'s properties, functions or links.")),
            }
        }
        if let Some(dated) = text("dated_by") {
            match reach(ont, &ty, &dated) {
                Ok(Reached::Value(kind)) if kind == "date" || kind == "timestamp" => {}
                Ok(_) => problems.push(format!("{which} is placed in time by `{dated}`, which isn't a date. Name one of {ty}'s dates.")),
                Err(why) => problems.push(format!("{which} is placed in time by `{dated}`, but {why}. Name one of {ty}'s dates.")),
            }
        }
        for column in strings(get(widget, "columns")) {
            if let Err(why) = reach(ont, &ty, &column) {
                problems.push(format!("{which} has the column `{column}`, but {why}. Name one of {ty}'s properties, functions or links."));
            }
        }
        if let Some(sort) = text("sort") {
            match reach(ont, &ty, &sort) {
                Ok(Reached::Value(_)) => {}
                Ok(_) => problems.push(format!("{which} sorts by `{sort}`, which is a record, not a value. Sort by one of its values, such as `{sort}.name`.")),
                Err(why) => problems.push(format!("{which} sorts by `{sort}`, but {why}. Sort by one of {ty}'s properties or functions.")),
            }
        }
        if let Some(rule) = text("rule")
            && !ont.object_types[&ty].rules.get(&rule).is_some_and(|r| r.kind == "flag")
        {
            problems.push(format!("{which} lists the flags of `{rule}`, which isn't a flag of {ty}. Name one of {ty}'s flags, or leave `rule` out for all of them."));
        }
    }
    for action in strings(get(entry, "quick_actions")) {
        let (ty, name_of) = action.split_once('.').unwrap_or_default();
        match ont.object_types.get(ty).and_then(|t| t.actions.get(name_of)) {
            Some(a) if a.target == "none" => {}
            Some(_) => problems.push(format!("The view `{name}` has the quick action `{action}`, which works on one {ty}, not a new one. Put it in a table's `actions` instead, or name an action that makes a record.")),
            None => problems.push(format!("The view `{name}` has the quick action `{action}`, which the model doesn't have. Name an action written `Type.action`, or take it out of app.yaml.")),
        }
    }
    problems
}

/// The type a measure, written `Type.function`, is over, or why it isn't one: `count` for any type, or a function of
/// the type over a set of its records.
fn measure_problem(ont: &Ontology, measure: &str) -> Result<String, String> {
    let Some((ty, function)) = measure.split_once('.') else { return Err("it isn't written `Type.function`".to_string()) };
    let Some(t) = ont.object_types.get(ty) else { return Err(format!("there's no type `{ty}`")) };
    match t.functions.get(function) {
        Some(f) if f.over == "set" => Ok(ty.to_string()),
        Some(_) => Err(format!("{ty}'s `{function}` is worked out for one record, not over a set of them")),
        None if function == "count" => Ok(ty.to_string()),
        None => Err(format!("{ty} has no measure `{function}`")),
    }
}

/// What a path of members ends at, from one type.
#[derive(Debug, Clone, PartialEq)]
pub enum Reached {
    /// A property or a function that gives a value, with its type.
    Value(String),
    /// One record, or a list of them, of a type.
    Records { ty: String, many: bool },
}

/// Who a type is linked from, by the inverse name each link gives it: name -> (the declaring type, `one` at this end).
fn inverses_of<'o>(ont: &'o Ontology, ty: &str) -> BTreeMap<&'o str, &'o str> {
    let mut found = BTreeMap::new();
    for (from, t) in &ont.object_types {
        for link in t.links.values() {
            if link.to == ty {
                found.insert(link.inverse.as_str(), from.as_str());
            }
        }
    }
    found
}

/// Follows a path such as `client.city` from a type, as a view's column names it.
pub fn reach(ont: &Ontology, ty: &str, path: &str) -> Result<Reached, String> {
    let mut at = ty.to_string();
    let mut reached = Reached::Records { ty: ty.to_string(), many: false };
    let segments: Vec<&str> = path.split('.').collect();
    for (i, segment) in segments.iter().enumerate() {
        if i > 0 && !matches!(reached, Reached::Records { .. }) {
            return Err(format!("`{}` is a value, so `{path}` can't go on from it", segments[..i].join(".")));
        }
        let t = ont.object_types.get(&at).ok_or_else(|| format!("there's no type `{at}`"))?;
        reached = if let Some(p) = t.properties.get(*segment) {
            Reached::Value(p.ty.clone())
        } else if let Some(link) = t.links.get(*segment) {
            Reached::Records { ty: link.to.clone(), many: link.cardinality == "many" }
        } else if let Some(f) = t.functions.get(*segment).filter(|f| f.over != "set") {
            match (f.returns.as_str(), f.of.as_deref()) {
                ("list", Some(of)) if ont.object_types.contains_key(of) => Reached::Records { ty: of.to_string(), many: true },
                (returns, _) if ont.object_types.contains_key(returns) => Reached::Records { ty: returns.to_string(), many: false },
                (returns, _) => Reached::Value(returns.to_string()),
            }
        } else if let Some(from) = inverses_of(ont, &at).get(segment) {
            let declared = &ont.object_types[*from].links.values().find(|l| l.to == at && l.inverse == *segment).map(|l| l.inverse_cardinality.clone()).unwrap_or_default();
            Reached::Records { ty: from.to_string(), many: declared != "one" }
        } else {
            return Err(format!("{at} has no `{segment}`"));
        };
        if let Reached::Records { ty, .. } = &reached {
            at = ty.clone();
        }
    }
    Ok(reached)
}

/// Checks an app's views against the model it's going into: every type, column, filter, sort and action a view names
/// has to be there, and every agent it suggests has to handle a flag the model raises. Each problem names the view
/// and what's missing, and says how to fix it.
pub fn check_views(app: &Yaml, ont: &Ontology) -> Vec<String> {
    let mut problems = check_shape(app);
    if !problems.is_empty() {
        return problems;
    }
    for entry in get(app, "entries").and_then(Yaml::as_sequence).into_iter().flatten() {
        let name = get(entry, "name").and_then(Yaml::as_str).unwrap_or_default();
        let view = get(entry, "view").and_then(Yaml::as_str).unwrap_or_default();
        if view == "files" {
            for ty in strings(get(entry, "of")) {
                let Some(t) = ont.object_types.get(&ty) else {
                    problems.push(format!("The view `{name}` lists the documents of `{ty}`, which the model doesn't have. Name a type the app adds or the model has, in `of`."));
                    continue;
                };
                // A file store's files and folders are what the store fills, so they're its standard interfaces' shape.
                for interface in ["FileItem", "FileContainer"].into_iter().filter(|i| t.implements.iter().any(|m| m.interface == *i)) {
                    let missing = interface_problems(ont, &ty, interface);
                    if !missing.is_empty() {
                        problems.push(format!("The view `{name}` lists {ty} as a {interface}, but {}. Give {ty} what a {interface} has, named as the language names it.", missing.join(", ")));
                    }
                }
            }
            continue;
        }
        if view == "overview" {
            problems.extend(overview_problems(entry, ont));
            continue;
        }
        if view == "backups" {
            continue;
        }
        let ty = get(entry, "type").and_then(Yaml::as_str).unwrap_or_default();
        let Some(t) = ont.object_types.get(ty) else {
            problems.push(format!("The view `{name}` is over `{ty}`, which the model doesn't have. Name a type the app adds or the model has, in its `type`."));
            continue;
        };
        if view == "board" {
            let group_by = get(entry, "group_by").and_then(Yaml::as_str).unwrap_or_default();
            match t.properties.get(group_by) {
                Some(p) if p.ty == "enum" && !p.values.is_empty() => {}
                Some(p) => problems.push(format!("The view `{name}` groups by `{group_by}`, which is {}, not an enum with values.", p.ty)),
                None => problems.push(format!("The view `{name}` groups by `{group_by}`, which {ty} doesn't have. Pick an enum property of {ty}.")),
            }
            if let Some(move_action) = get(entry, "move_action").and_then(Yaml::as_str)
                && !t.actions.contains_key(move_action)
            {
                problems.push(format!("The view `{name}` uses `move_action: {move_action}`, which {ty} doesn't have."));
            }
            problems.extend(board_problems(entry, ont, ty));
        }
        if view == "calendar" {
            problems.extend(calendar_problems(entry, ont, ty));
        }
        problems.extend(worked_problems(entry, ont, ty));
        if view == "thread" {
            let missing = thread_problems(ont, ty);
            if !missing.is_empty() {
                let threadable = &sepia_ontology::load::standard().0["Threadable"];
                problems.push(format!(
                    "The view `{name}` shows {ty} as threads, but {}. A thread's type is the language's `Threadable`, with {}, which the mailbox fills: add what's missing to {ty}, or show it as a table.",
                    missing.join(", "),
                    threadable.properties.iter().map(|(n, p)| format!("`{n}` ({})", p.ty)).collect::<Vec<_>>().join(", ")
                ));
            }
        }
        for (what, paths) in [("column", strings(get(entry, "columns"))), ("filter", strings(get(entry, "filters")))] {
            for path in paths {
                if let Err(why) = reach(ont, ty, &path) {
                    problems.push(format!("The view `{name}` has the {what} `{path}`, but {why}. Name one of {ty}'s properties, functions or links, or take it out of app.yaml."));
                }
            }
        }
        if let Some(by) = get(entry, "sort").and_then(|s| get(s, "by")).and_then(Yaml::as_str) {
            match reach(ont, ty, by) {
                Ok(Reached::Value(_)) => {}
                Ok(_) => problems.push(format!("The view `{name}` sorts by `{by}`, which is a record, not a value. Sort by one of its values, such as `{by}.name`.")),
                Err(why) => problems.push(format!("The view `{name}` sorts by `{by}`, but {why}. Sort by one of {ty}'s properties or functions.")),
            }
        }
        for action in strings(get(entry, "actions")) {
            if !t.actions.contains_key(&action) {
                problems.push(format!("The view `{name}` shows the action `{action}`, which {ty} doesn't have. Name one of {ty}'s actions, or take it out of app.yaml."));
            }
        }
    }
    for agent in get(app, "agents").and_then(Yaml::as_sequence).into_iter().flatten() {
        let id = get(agent, "id").and_then(Yaml::as_str).unwrap_or_default();
        if let Some(level) = get(agent, "level").and_then(Yaml::as_str).filter(|l| !ont.levels.iter().any(|m| m == l)) {
            problems.push(format!("The agent `{id}` works at `{level}`, which isn't a level of the model. Use one of {}.", ont.levels.join(", ")));
        }
        let handles = strings(get(agent, "handles"));
        if handles.is_empty() {
            problems.push(format!("The agent `{id}` handles nothing. Give `handles`: the flags it handles, written Type.rule."));
        }
        for handled in handles {
            let flag = handled.split_once('.').and_then(|(ty, rule)| ont.object_types.get(ty).and_then(|t| t.rules.get(rule)));
            if !flag.is_some_and(|r| r.kind == "flag") {
                problems.push(format!("The agent `{id}` handles `{handled}`, which isn't a flag in the model. Name a flag, written Type.rule."));
            }
        }
    }
    problems
}

/// What's wrong with a calendar against the model: its `date` has to be one of its type's dates, or a moment when it's
/// drawn by the hour, and its `late` and `open` yes or no.
fn calendar_problems(entry: &Yaml, ont: &Ontology, ty: &str) -> Vec<String> {
    let mut problems = Vec::new();
    let name = get(entry, "name").and_then(Yaml::as_str).unwrap_or_default();
    let date = get(entry, "date").and_then(Yaml::as_str).unwrap_or_default();
    let hours = get(entry, "hours").and_then(Yaml::as_bool).unwrap_or(false);
    match reach(ont, ty, date) {
        Ok(Reached::Value(kind)) if kind == "timestamp" => {}
        Ok(Reached::Value(kind)) if kind == "date" && !hours => {}
        Ok(Reached::Value(kind)) if kind == "date" => {
            problems.push(format!("The view `{name}` shows `{date}` by the hour, but it's a date, with no time of day. Take out `hours`, or name one of {ty}'s timestamps."))
        }
        Ok(_) => problems.push(format!("The view `{name}` places records by `{date}`, which isn't a date. Name one of {ty}'s dates.")),
        Err(why) => problems.push(format!("The view `{name}` places records by `{date}`, but {why}. Name one of {ty}'s dates.")),
    }
    problems.extend(marker_problems(entry, ont, ty));
    problems
}

/// What's wrong with a view's `late` and `open` against the model: each has to be yes or no.
fn marker_problems(entry: &Yaml, ont: &Ontology, ty: &str) -> Vec<String> {
    let mut problems = Vec::new();
    let name = get(entry, "name").and_then(Yaml::as_str).unwrap_or_default();
    for key in ["late", "open"] {
        if let Some(path) = get(entry, key).and_then(Yaml::as_str) {
            match reach(ont, ty, path) {
                Ok(Reached::Value(kind)) if kind == "boolean" => {}
                Ok(_) => problems.push(format!("The view `{name}` marks `{key}` by `{path}`, which isn't yes or no. Name one of {ty}'s yes-or-no properties or functions.")),
                Err(why) => problems.push(format!("The view `{name}` marks `{key}` by `{path}`, but {why}. Name one of {ty}'s yes-or-no properties or functions.")),
            }
        }
    }
    problems
}

/// What's wrong with a board's cards and column heads against the model: `since` has to be a date, `owner` a value,
/// `sum` one of the type's measures over a set, and `late` and `open` yes or no.
fn board_problems(entry: &Yaml, ont: &Ontology, ty: &str) -> Vec<String> {
    let mut problems = marker_problems(entry, ont, ty);
    let name = get(entry, "name").and_then(Yaml::as_str).unwrap_or_default();
    if let Some(since) = get(entry, "since").and_then(Yaml::as_str) {
        match reach(ont, ty, since) {
            Ok(Reached::Value(kind)) if kind == "date" || kind == "timestamp" => {}
            Ok(_) => problems.push(format!("The view `{name}` counts days from `{since}`, which isn't a date. Name one of {ty}'s dates, such as when a record reached its stage.")),
            Err(why) => problems.push(format!("The view `{name}` counts days from `{since}`, but {why}. Name one of {ty}'s dates.")),
        }
    }
    if let Some(owner) = get(entry, "owner").and_then(Yaml::as_str) {
        match reach(ont, ty, owner) {
            Ok(Reached::Value(_)) => {}
            Ok(_) => problems.push(format!("The view `{name}` shows `{owner}` as each card's owner, which is a record. Name the value that says who it is, such as `{owner}.name`.")),
            Err(why) => problems.push(format!("The view `{name}` shows `{owner}` as each card's owner, but {why}. Name one of {ty}'s properties.")),
        }
    }
    if let Some(sum) = get(entry, "sum").and_then(Yaml::as_str)
        && let Err(why) = measure_problem(ont, &format!("{ty}.{sum}"))
    {
        problems.push(format!("The view `{name}` sums `{sum}` in each column, but {why}. Name one of {ty}'s measures over a set, such as a total."));
    }
    problems
}

/// What's wrong with a table's or board's `quick_edit` and `queue_mode` against the model: each field changed in place
/// needs an action of its own, and a queue's call and log have to be a property and an action of the type.
fn worked_problems(entry: &Yaml, ont: &Ontology, ty: &str) -> Vec<String> {
    let mut problems = Vec::new();
    let name = get(entry, "name").and_then(Yaml::as_str).unwrap_or_default();
    for field in strings(get(entry, "quick_edit")) {
        if !ont.object_types[ty].properties.contains_key(&field) {
            problems.push(format!("The view `{name}` changes `{field}` in place, which isn't one of {ty}'s properties. Name a property of {ty}, or take it out of `quick_edit`."));
        } else if field_actions(ont, ty, &field).is_empty() {
            problems.push(format!("The view `{name}` changes `{field}` in place, but no action of {ty} sets it from a parameter of that name. Give {ty} one, such as `edit`, or take it out of `quick_edit`."));
        }
    }
    let queue = get(entry, "queue_mode");
    if let Some(call) = queue.and_then(|q| get(q, "call")).and_then(Yaml::as_str) {
        match reach(ont, ty, call) {
            Ok(Reached::Value(_)) => {}
            Ok(_) => problems.push(format!("The view `{name}`'s queue calls `{call}`, which is a record. Name the property that holds the number, such as `phone`.")),
            Err(why) => problems.push(format!("The view `{name}`'s queue calls `{call}`, but {why}. Name the property that holds the number.")),
        }
    }
    if let Some(log) = queue.and_then(|q| get(q, "log")).and_then(Yaml::as_str) {
        match ont.object_types[ty].actions.get(log) {
            Some(a) if a.target != "none" => {}
            Some(_) => problems.push(format!("The view `{name}`'s queue logs a call with `{log}`, which makes a new {ty}. Name an action on one {ty}.")),
            None => problems.push(format!("The view `{name}`'s queue logs a call with `{log}`, which {ty} doesn't have. Name one of {ty}'s actions, or take out `log`.")),
        }
    }
    problems
}

/// The actions that change one of a type's properties in place, the one with the fewest parameters first: those on a
/// record that take a parameter of the property's name and set the property. Nothing here knows what a field means.
pub fn field_actions(ont: &Ontology, ty: &str, field: &str) -> Vec<String> {
    use sepia_ontology::model::Effect;
    let Some(t) = ont.object_types.get(ty) else { return Vec::new() };
    let mut found: Vec<(usize, &String)> = t
        .actions
        .iter()
        .filter(|(_, a)| a.target != "none" && a.params.contains_key(field))
        .filter(|(_, a)| a.effects.iter().any(|e| matches!(e, Effect::Set(set) if set.contains_key(field))))
        .map(|(name, a)| (a.params.len(), name))
        .collect();
    found.sort();
    found.into_iter().map(|(_, name)| name.clone()).collect()
}
