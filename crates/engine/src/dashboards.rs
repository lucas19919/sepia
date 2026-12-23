//! Dashboards: boards of charts, lists and other widgets. A widget is stored as the read it comes from, one tool and its
//! arguments, with how to draw it, and it runs again each time someone looks, through the guard at their clearance,
//! with no model. So the same data always gives the same number, and nobody sees more than they could ask for.
//!
//! Each person has a home board, which their home shows, and any others they make or that are shared with them. A board
//! can be about one record of a type, so the same board shows any vessel or any customer: `$record` in a widget's
//! arguments stands for the record it's opened on.
//!
//! A widget is written at its writer's clearance, its title and its read alike, and its result and errors can echo
//! what was written. A widget built only from the model's names, which the viewer may read, carries nothing of its
//! writer's, so it runs for anyone at their own clearance. One that carries a person's typed filter, expression or
//! value isn't run for a viewer cleared for less than its writer: a board shows it as withheld, and reading or
//! exporting it alone is refused. `withheld` is that one check.
//!
//! An analysis on a board is the one exception, decided with the Analyse mock: it stays the
//! same analysis there, its conditions show as written, and it's read at each viewer's clearance, unless its question
//! asks about something they can't read, when it's withheld whole, as a shared analysis is.
//!
//! A board is shared through `share` with `board`, and its shares are kept with every other kind's, in `sepia.shares`
//! with kind `board`. `sepia.dashboard_shares`, where they were kept before, is no longer read or written.

use crate::{Actor, Engine};
use serde_json::{Map, Value, json};

/// How a widget is drawn. A pivot is a table of an analysis broken down by two things at once, `by` and `across`, and a
/// map is bars of an analysis broken down by a place (its result says `by_place`), since the store keeps a widget's
/// kind to these.
pub const KINDS: [&str; 9] = ["number", "bars", "line", "table", "records", "flags", "decisions", "graph", "heading"];

/// The reads a widget can be made of. None of them changes anything. A heading reads nothing.
pub const READS: [&str; 7] = ["metric", "query", "flags", "proposals", "decisions", "neighbourhood", "analysis"];

/// How an analysis on a board can be drawn: its whole, its breakdown as a table, or pivoted as one, as bars, or as a map
/// when it breaks down by a place, or over time.
const ANALYSIS_KINDS: [&str; 4] = ["number", "table", "bars", "line"];

/// Whether a board is shared with the person whose id is the parameter `$n`, by themselves or through a team, for a
/// query that calls the board `d`.
pub(crate) fn shared_with(n: u8) -> String {
    format!(
        "EXISTS (SELECT 1 FROM sepia.shares s WHERE s.kind = 'board' AND s.item = d.id
                 AND (s.person = ${n} OR s.team_id IN (SELECT team_id FROM sepia.team_members WHERE person = ${n})))"
    )
}

/// How wide a widget can be, in twelfths of the board.
const WIDTHS: [i32; 4] = [3, 4, 6, 12];

const LONGEST_TITLE: usize = 120;

/// How many charts a starter board makes from the model's own questions.
const MOST_STARTERS: usize = 6;

fn refused(code: &str, message: impl Into<String>) -> Value {
    json!({ "error": code, "message": message.into() })
}

fn people_only(actor: &Actor) -> Option<Value> {
    (actor.kind != "person").then(|| refused("people_only", "Dashboards are for people."))
}

pub(crate) fn default_width(kind: &str) -> i32 {
    match kind {
        "number" => 3,
        "heading" => 12,
        _ => 6,
    }
}

/// What the writer of a title was cleared for, as it's stored with the title.
fn writer(actor: &Actor) -> (i32, Vec<String>) {
    (actor.clearance.level as i32, actor.clearance.compartments.iter().cloned().collect())
}

/// Whether a viewer may read a title as it was written: they're cleared at least as high as its writer was.
/// The stamp every widget and board saved before writers were stamped (2026-11-08) has: the column's default when it
/// was added.
const UNSTAMPED: i32 = 1000;

/// Who a widget or board counts as written by. One saved before writers were stamped counts as written by its board's
/// owner, at the owner's clearance now, so the owner still sees their own and anyone else sees it only if cleared for
/// them. An owner who can't be found leaves it unstamped, which nobody is cleared for.
pub fn stamp(client: &mut postgres::Client, levels: &[String], owner: &str, level: i32, compartments: Vec<String>) -> (i32, Vec<String>) {
    if level != UNSTAMPED {
        return (level, compartments);
    }
    let found = client.query_opt("SELECT level, compartments FROM sepia.actors WHERE id = $1", &[&owner]).ok().flatten();
    match found.and_then(|r| levels.iter().position(|l| *l == r.get::<_, String>(0)).map(|at| (at as i32, r.get::<_, Vec<String>>(1)))) {
        Some(theirs) => theirs,
        None => (level, compartments),
    }
}

pub(crate) fn sees_title(viewer: &Actor, level: i32, compartments: &[String]) -> bool {
    viewer.clearance.level as i32 >= level && compartments.iter().all(|c| viewer.clearance.compartments.contains(c))
}

fn words(name: &str) -> String {
    let spaced: String = name.chars().flat_map(|c| if c.is_uppercase() { vec![' ', c.to_ascii_lowercase()] } else { vec![c] }).collect();
    let text = spaced.replace('_', " ").trim().to_string();
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => text,
    }
}

/// A tile shaped exactly like the starter board's signals tile (open signals counted by rule) and titled exactly
/// "Open flags", the title Sepia first gave it, reads as "Open signals". Any other title, or any other tile,
/// stays as it was written.
fn renamed_starter(kind: &str, source: &Value, title: String) -> String {
    let starter = kind == "flags" && source["tool"] == "flags" && source["args"] == serde_json::json!({ "counts": true });
    if starter && title == "Open flags" { "Open signals".to_string() } else { title }
}

/// The kind of the account an embedded board is read as when nobody is signed in to Sepia where it's shown: cleared for
/// the level the embed was made for and no compartments, and only ever reading. On the record it's `embed:N`.
pub const EMBED: &str = "embed";

/// What a viewer is shown for a widget made by someone cleared for more than them, which isn't run for them at all.
pub const WITHHELD_TITLE: &str = "A chart you aren't cleared for";

/// What a viewer is told when they read or export such a widget on its own.
pub const WITHHELD_REFUSAL: &str = "This chart was made by someone with more clearance than you. Ask them, or pin your own.";

/// A title made from a widget's read, for a viewer not cleared for the one written. Only a model-only widget is shown
/// with it, so every name it quotes is one the viewer may read.
fn made_title(kind: &str, source: &Value) -> String {
    let args = &source["args"];
    match source["tool"].as_str().unwrap_or_default() {
        "metric" => {
            let name = args["name"].as_str().unwrap_or_default();
            let (ty, function) = name.split_once('.').unwrap_or(("", name));
            let by = args["group_by"].as_str().map(|g| format!(", by {}", words(g.rsplit('.').next().unwrap_or(g)).to_lowercase())).unwrap_or_default();
            format!("{} of {}{by}", words(function), words(ty).to_lowercase())
        }
        "query" => words(args["type"].as_str().unwrap_or("Records")),
        "analysis" => {
            let name = args["measure"].as_str().unwrap_or_default();
            let (ty, function) = name.split_once('.').unwrap_or(("", name));
            let what = if function == "count" { format!("How many {}", words(ty).to_lowercase()) } else { format!("{} of {}", words(function), words(ty).to_lowercase()) };
            let by = |key: &str| args[key].as_str().map(|g| words(g.rsplit('.').next().unwrap_or(g)).to_lowercase());
            match (by("by"), by("across")) {
                (Some(by), Some(across)) => format!("{what}, by {by} and {across}"),
                (Some(by), None) => format!("{what}, by {by}"),
                _ => what,
            }
        }
        "flags" => "Open signals".to_string(),
        "proposals" | "decisions" => "Decisions".to_string(),
        _ if kind == "heading" => String::new(),
        _ => "Chart".to_string(),
    }
}

/// Words that look like names but are values or operators in an expression, so never a plain name.
const NOT_NAMES: [&str; 8] = ["true", "false", "null", "in", "and", "or", "not", "has"];

/// Whether `name` is a plain name in the model, identifiers joined by dots, with no expression, operator or value.
fn plain(name: &str) -> bool {
    !name.is_empty()
        && name.split('.').all(|part| {
            part.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
                && part.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                && !NOT_NAMES.contains(&part.to_ascii_lowercase().as_str())
        })
}

/// Whether a widget is built only from the model: today's chart kinds, a read whose arguments use only the keys it's
/// allowed, and in them nothing but plain model names the viewer may read (the type, the metric, what it groups by, its
/// columns, the rule it lists) and Sepia's own fixed words, such as a decision's state. Any filter, expression, value a
/// person typed, record, or key not on the list makes it not model-only. Each name is checked the way a read checks it.
pub(crate) fn model_only(engine: &Engine<'_>, viewer: &Actor, kind: &str, source: &Value) -> bool {
    if !KINDS.contains(&kind) {
        return false;
    }
    if kind == "heading" {
        return true;
    }
    // Exactly a tool and its arguments: anything else stored beside them would reach the viewer with the chart.
    if source.as_object().is_none_or(|o| o.len() != 2 || !o.contains_key("tool") || !o.contains_key("args")) {
        return false;
    }
    let Some(args) = source["args"].as_object() else { return false };
    let tool = source["tool"].as_str().unwrap_or_default();
    let readable_type = |ty: &str| engine.can_read_type(viewer, ty);
    // A plain name on a type, such as a property or a path along links, that the viewer may read.
    let readable_on = |ty: &str, name: &str| {
        plain(name) && engine.check(ty, name).is_ok_and(|checked| engine.covers(viewer, ty, &checked.reads))
    };
    let allowed = |keys: &[&str]| args.keys().all(|k| keys.contains(&k.as_str()));
    // A signal rule of the type, which the viewer may read: its name is the model's, and listing by it reveals nothing
    // more than they may see.
    let readable_rule = |ty: &str, rule: &str| {
        plain(rule)
            && engine.compiled.ontology.object_types.get(ty).and_then(|t| t.rules.get(rule)).is_some_and(|r| r.kind == "flag")
            && viewer.clearance.covers(&engine.checker.member_need(ty, rule))
    };
    let text = |key: &str| args.get(key).and_then(Value::as_str);
    match tool {
        "metric" => {
            if !allowed(&["name", "group_by"]) {
                return false;
            }
            let Some((ty, function)) = text("name").and_then(|n| n.split_once('.')) else { return false };
            let Some(t) = engine.compiled.ontology.object_types.get(ty) else { return false };
            let function_ok = match t.functions.get(function) {
                Some(f) => f.over == "set" && viewer.clearance.covers(&engine.checker.member_need(ty, function)),
                None => function == "count",
            };
            readable_type(ty) && function_ok && args.get("group_by").is_none_or(|g| g.as_str().is_some_and(|g| readable_on(ty, g)))
        }
        "query" => {
            if !allowed(&["type", "fields", "limit", "flagged", "sort", "descending"]) {
                return false;
            }
            let Some(ty) = text("type").filter(|ty| readable_type(ty)) else { return false };
            let fields_ok = args.get("fields").is_none_or(|f| f.as_array().is_some_and(|f| f.iter().all(|n| n.as_str().is_some_and(|n| readable_on(ty, n)))));
            let flagged_ok = args.get("flagged").is_none_or(|r| r.as_str().is_some_and(|r| readable_rule(ty, r)));
            let sort_ok = args.get("sort").is_none_or(|s| s.as_str().is_some_and(|s| readable_on(ty, s)));
            let limit_ok = args.get("limit").is_none_or(Value::is_u64);
            let descending_ok = args.get("descending").is_none_or(Value::is_boolean);
            fields_ok && flagged_ok && sort_ok && limit_ok && descending_ok
        }
        "flags" => {
            if !allowed(&["counts", "type", "rule", "severity", "limit"]) {
                return false;
            }
            let ty = text("type");
            let type_ok = args.get("type").is_none_or(|_| ty.is_some_and(|ty| readable_type(ty)));
            let rule_ok = args.get("rule").is_none_or(|r| r.as_str().is_some_and(|r| ty.is_some_and(|ty| readable_rule(ty, r))));
            let severity_ok = args.get("severity").is_none_or(|s| s.as_str().is_some_and(|s| ["low", "medium", "high"].contains(&s)));
            let counts_ok = args.get("counts").is_none_or(Value::is_boolean);
            let limit_ok = args.get("limit").is_none_or(Value::is_u64);
            type_ok && rule_ok && severity_ok && counts_ok && limit_ok
        }
        "proposals" => allowed(&["state"]) && args.get("state").is_none_or(|s| s.as_str().is_some_and(|s| ["waiting", "pending", "unknown"].contains(&s))),
        // The Decisions queue is the viewer's own, read as them, so only which kind and how many are the writer's.
        "decisions" => {
            allowed(&["kind", "limit"])
                && args.get("kind").is_none_or(|k| k.as_str().is_some_and(|k| crate::queue::KINDS.contains(&k)))
                && args.get("limit").is_none_or(Value::is_u64)
        }
        // A neighbourhood names a record, and anything else isn't a read a board makes.
        _ => false,
    }
}

/// One widget as stored: what the one rule below needs to decide whether a viewer may have it run.
pub struct Written<'a> {
    pub writer_level: i32,
    pub writer_compartments: &'a [String],
    pub kind: &'a str,
    pub source: &'a Value,
}

/// The one rule for a widget made by someone cleared for more than the viewer: if it's
/// built only from the model's names the viewer may read (`model_only`), it runs for them at their own clearance, since
/// nothing in it is its writer's. Otherwise it carries a person's typed filter, expression or value, everything its
/// result and errors echo of them, and for this viewer it isn't run at all and nothing of its definition is shown. A
/// board shows it as withheld, and reading or exporting it on its own is refused. Every path that runs a widget checks
/// this first, and nowhere else decides it.
///
/// An analysis is read as a shared analysis is (decision 6, settled 2026-11-28): its conditions show as written and it
/// runs at the viewer's clearance, unless its question asks about something they can't read, when it's withheld whole.
pub fn withheld(engine: &mut Engine<'_>, viewer: &Actor, widget: &Written<'_>) -> bool {
    if sees_title(viewer, widget.writer_level, widget.writer_compartments) {
        return false;
    }
    if widget.source["tool"] == "analysis" {
        let only_a_read = widget.source.as_object().is_some_and(|o| o.len() == 2 && o.contains_key("args"));
        return !(ANALYSIS_KINDS.contains(&widget.kind) && only_a_read && engine.analysis_shown_to(viewer, &widget.source["args"]));
    }
    !model_only(engine, viewer, widget.kind, widget.source)
}

/// The title a viewer is shown for a widget that isn't withheld from them: what was written, in today's words if Sepia
/// wrote it, if they're cleared for its writer, and otherwise one made from its model-only read.
pub fn shown_title(viewer: &Actor, widget: &Written<'_>, written: String) -> String {
    if sees_title(viewer, widget.writer_level, widget.writer_compartments) {
        renamed_starter(widget.kind, widget.source, written)
    } else {
        made_title(widget.kind, widget.source)
    }
}

/// A board's title for a viewer: what was written, if they're cleared for what its writer was, and otherwise who it's
/// from, which says nothing the writer saw.
pub(crate) fn board_title(viewer: &Actor, owner: &str, writer_level: i32, writer_compartments: &[String], written: String) -> String {
    if sees_title(viewer, writer_level, writer_compartments) {
        written
    } else if owner == viewer.id {
        "Your board".to_string()
    } else {
        format!("Shared by {owner}")
    }
}

/// The person's home board, made the first time it's needed, and started from the model.
fn home_of(engine: &mut Engine<'_>, actor: &Actor) -> Result<i64, postgres::Error> {
    if let Some(row) = engine.client.query_opt("SELECT id FROM sepia.dashboards WHERE owner = $1 AND is_home", &[&actor.id])? {
        return Ok(row.get(0));
    }
    let (level, compartments) = writer(actor);
    let row = engine.client.query_one(
        "INSERT INTO sepia.dashboards (owner, title, is_home, writer_level, writer_compartments) VALUES ($1, 'Home', true, $2, $3)
         ON CONFLICT (owner) WHERE is_home DO UPDATE SET title = EXCLUDED.title RETURNING id, (xmax = 0)",
        &[&actor.id, &level, &compartments],
    )?;
    let (id, made): (i64, bool) = (row.get(0), row.get(1));
    if made {
        seed(engine, actor, id, true);
    }
    Ok(id)
}

/// A board the person may see, by its id or `home`, whether they own it, and whether they may change it.
fn access(engine: &mut Engine<'_>, actor: &Actor, which: &str) -> Result<Option<(i64, bool, bool)>, postgres::Error> {
    if which == "home" {
        return home_of(engine, actor).map(|id| Some((id, true, true)));
    }
    let Ok(id) = which.parse::<i64>() else { return Ok(None) };
    let row = engine.client.query_opt(
        "SELECT d.id, d.owner = $2, COALESCE(bool_or(s.can_edit), false)
         FROM sepia.dashboards d
         LEFT JOIN sepia.shares s ON s.kind = 'board' AND s.item = d.id
              AND (s.person = $2 OR s.team_id IN (SELECT team_id FROM sepia.team_members WHERE person = $2))
         WHERE d.id = $1
         GROUP BY d.id
         HAVING d.owner = $2 OR count(s.id) > 0",
        &[&id, &actor.id],
    )?;
    Ok(row.map(|r| {
        let mine: bool = r.get(1);
        (r.get(0), mine, mine || r.get::<_, bool>(2))
    }))
}

/// The person's boards, and the ones shared with them, by themselves or through a team.
pub fn list(engine: &mut Engine<'_>, actor: &Actor) -> Value {
    if let Some(no) = people_only(actor) {
        return no;
    }
    if home_of(engine, actor).is_err() {
        return refused("failed", "The dashboards couldn't be read.");
    }
    let rows = engine.client.query(
        &format!(
            "SELECT d.id, d.title, d.is_home, d.owner, d.about_type, d.writer_level, d.writer_compartments,
                    (SELECT count(*) FROM sepia.widgets w WHERE w.dashboard_id = d.id)
             FROM sepia.dashboards d
             WHERE d.owner = $1 OR {}
             ORDER BY d.owner <> $1, d.is_home DESC, d.id",
            shared_with(1)
        ),
        &[&actor.id],
    );
    let Ok(rows) = rows else { return refused("failed", "The dashboards couldn't be read.") };
    let boards: Vec<Value> = rows
        .iter()
        .map(|r| {
            let owner: String = r.get(3);
            let mine = owner == actor.id;
            let (level, compartments) = stamp(&mut engine.client, &engine.compiled.ontology.levels, &owner, r.get(5), r.get(6));
            let title = board_title(actor, &owner, level, &compartments, r.get::<_, String>(1));
            json!({
                "id": r.get::<_, i64>(0),
                "title": title,
                "home": r.get::<_, bool>(2) && mine,
                "mine": mine,
                "owner": owner,
                "about_type": r.get::<_, Option<String>>(4).filter(|ty| engine.can_read_type(actor, ty)),
                "charts": r.get::<_, i64>(7),
            })
        })
        .collect();
    json!({ "dashboards": boards })
}

/// A new board, empty or about one record of a type.
pub fn create(engine: &mut Engine<'_>, actor: &Actor, body: &Value) -> Value {
    if let Some(no) = people_only(actor) {
        return no;
    }
    let title = body["title"].as_str().unwrap_or_default().trim();
    if title.is_empty() || title.chars().count() > LONGEST_TITLE {
        return refused("bad_title", format!("A dashboard needs a name of at most {LONGEST_TITLE} characters."));
    }
    let about = body["about_type"].as_str().filter(|t| !t.is_empty());
    if let Some(ty) = about {
        // A type the person can't read is one that doesn't exist.
        let tried = engine.call(actor, "query", &json!({ "type": ty, "limit": 1, "fields": [] }));
        if tried.get("error").is_some() {
            return refused("unknown_type", format!("There's no type called {ty} that you can read."));
        }
    }
    let (level, compartments) = writer(actor);
    engine.logged_change(actor, "dashboards.create", body, |engine| match engine.client.query_one(
        "INSERT INTO sepia.dashboards (owner, title, about_type, writer_level, writer_compartments) VALUES ($1, $2, $3, $4, $5) RETURNING id",
        &[&actor.id, &title, &about, &level, &compartments],
    ) {
        Ok(row) => json!({ "id": row.get::<_, i64>(0), "title": title, "about_type": about }),
        Err(_) => refused("failed", "The dashboard couldn't be made."),
    })
}

/// What goes on the audit log for a change to a board: which board or widget, and what was asked.
fn asked(key: &str, which: Value, body: &Value) -> Value {
    let mut args = body.as_object().cloned().unwrap_or_default();
    args.insert(key.to_string(), which);
    Value::Object(args)
}

/// A person's home board is made, and filled through calls of its own, the first time it's needed. Those calls can't
/// run inside `logged_change`'s transaction, so a change that names `home` makes sure it's there before it starts.
fn home_made_first(engine: &mut Engine<'_>, actor: &Actor, which: &str) {
    if which == "home" && people_only(actor).is_none() {
        let _ = home_of(engine, actor);
    }
}

/// Renames a board. Only its owner may. It goes on the audit log, as every change to a board does.
pub fn rename(engine: &mut Engine<'_>, actor: &Actor, which: &str, body: &Value) -> Value {
    home_made_first(engine, actor, which);
    engine.logged_change(actor, "dashboards.rename", &asked("board", json!(which), body), |engine| rename_checked(engine, actor, which, body))
}

fn rename_checked(engine: &mut Engine<'_>, actor: &Actor, which: &str, body: &Value) -> Value {
    if let Some(no) = people_only(actor) {
        return no;
    }
    let Ok(Some((id, true, _))) = access(engine, actor, which) else { return refused("not_found", "There's no such dashboard, or it isn't yours.") };
    let title = body["title"].as_str().unwrap_or_default().trim();
    if title.is_empty() || title.chars().count() > LONGEST_TITLE {
        return refused("bad_title", format!("A dashboard needs a name of at most {LONGEST_TITLE} characters."));
    }
    let (level, compartments) = writer(actor);
    match engine.client.execute("UPDATE sepia.dashboards SET title = $2, writer_level = $3, writer_compartments = $4 WHERE id = $1", &[&id, &title, &level, &compartments]) {
        Ok(_) => json!({ "id": id, "title": title }),
        Err(_) => refused("failed", "The dashboard couldn't be renamed."),
    }
}

/// Deletes a board and its widgets. Only its owner may, and a home board stays, since every person has one.
pub fn remove(engine: &mut Engine<'_>, actor: &Actor, which: &str) -> Value {
    home_made_first(engine, actor, which);
    engine.logged_change(actor, "dashboards.delete", &json!({ "board": which }), |engine| remove_checked(engine, actor, which))
}

fn remove_checked(engine: &mut Engine<'_>, actor: &Actor, which: &str) -> Value {
    if let Some(no) = people_only(actor) {
        return no;
    }
    let Ok(Some((id, true, _))) = access(engine, actor, which) else { return refused("not_found", "There's no such dashboard, or it isn't yours.") };
    if engine.client.query_opt("SELECT 1 FROM sepia.dashboards WHERE id = $1 AND is_home", &[&id]).ok().flatten().is_some() {
        return refused("is_home", "Your home board can't be deleted. Remove its widgets instead.");
    }
    match engine.client.execute("DELETE FROM sepia.dashboards WHERE id = $1 AND owner = $2", &[&id, &actor.id]) {
        // Its shares point at it by id, with nothing to take them away with it.
        Ok(_) => match engine.client.execute("DELETE FROM sepia.shares WHERE kind = 'board' AND item = $1", &[&id]) {
            Ok(_) => json!({ "removed": id }),
            Err(_) => refused("failed", "The dashboard couldn't be deleted."),
        },
        Err(_) => refused("failed", "The dashboard couldn't be deleted."),
    }
}

/// Puts the record a board is opened on in place of `$record`: as itself where an argument is only that, and as
/// `record("…")` inside an expression. The record is written as a quoted literal, so it can't change the expression.
pub(crate) fn with_record(value: &Value, object: &str) -> Value {
    match value {
        Value::String(s) if s == "$record" => json!(object),
        Value::String(s) if s.contains("$record") => {
            let literal = serde_json::to_string(object).unwrap_or_default();
            json!(s.replace("$record", &format!("record({literal})")))
        }
        Value::Array(items) => Value::Array(items.iter().map(|v| with_record(v, object)).collect()),
        Value::Object(map) => Value::Object(map.iter().map(|(k, v)| (k.clone(), with_record(v, object))).collect::<Map<_, _>>()),
        other => other.clone(),
    }
}

pub(crate) fn mentions_record(value: &Value) -> bool {
    value.to_string().contains("$record")
}

/// Runs one widget's read, with the board's record put in, at the viewer's clearance.
fn run(engine: &mut Engine<'_>, actor: &Actor, kind: &str, source: &Value, about: Option<&str>) -> Value {
    if kind == "heading" {
        return json!({});
    }
    let tool = source["tool"].as_str().unwrap_or_default();
    if !READS.contains(&tool) {
        return refused("not_a_read", "This widget isn't a read.");
    }
    let args = match about {
        Some(object) => with_record(&source["args"], object),
        None if mentions_record(&source["args"]) => return refused("needs_record", "Open this board on a record to see this."),
        None => source["args"].clone(),
    };
    timed(engine, actor, tool, &args, READ_LIMIT_SECONDS)
}

/// How long one widget's read may take on a board, and when a starter is tried on a new board.
const READ_LIMIT_SECONDS: u64 = 20;
const STARTER_LIMIT_SECONDS: u64 = 3;

/// A read with a time limit. One that runs out says it took too long, so a board never waits on it for ever.
fn timed(engine: &mut Engine<'_>, actor: &Actor, tool: &str, args: &Value, seconds: u64) -> Value {
    let _ = engine.client.batch_execute(&format!("SET statement_timeout = '{seconds}s'"));
    let started = std::time::Instant::now();
    let result = engine.call(actor, tool, args);
    // Back to the connection's own limit, never `RESET`, which would leave it with none for every later request on this
    // thread's connection.
    let _ = engine.client.batch_execute(&format!("SET statement_timeout = '{}'", crate::engine::STATEMENT_TIMEOUT));
    if result.get("error").is_some() && started.elapsed().as_secs_f64() >= seconds as f64 * 0.95 {
        return refused("too_slow", "This took too long to read.");
    }
    result
}

/// What a widget's read depends on: the day, since an analysis names its period from today, the newest sync, the actions
/// that finished, and the flags. While none of them changes, a widget shows the same thing to the same viewer, so its
/// last result can be shown again.
fn data_stamp(engine: &mut Engine<'_>) -> Option<String> {
    engine
        .client
        .query_one(
            "SELECT concat_ws('|',
                current_date,
                (SELECT max(id) FROM sepia.syncs),
                (SELECT count(*) || ':' || COALESCE(max(id), 0) FROM sepia.runs WHERE state IN ('done', 'not_done', 'unknown')),
                (SELECT COALESCE(max(id), 0) || ':' || count(closed_at) FROM sepia.flags),
                (SELECT COALESCE(max(id), 0) FROM sepia.history))",
            &[],
        )
        .ok()
        .map(|r| r.get(0))
}

/// Who sees a cached result: the viewer, at the clearance they hold now, so a changed clearance reads afresh.
fn viewer_key(actor: &Actor) -> String {
    let mut compartments: Vec<&String> = actor.clearance.compartments.iter().collect();
    compartments.sort();
    format!("{}@{}:{}", actor.id, actor.clearance.level, compartments.iter().map(|c| c.as_str()).collect::<Vec<_>>().join(","))
}

/// The kinds whose read can be kept: reads of records, not of what waits on whom, which is quick and changes often.
fn cacheable(kind: &str) -> bool {
    matches!(kind, "number" | "bars" | "line" | "table" | "records" | "graph")
}

/// A number widget's value, kept once a day for each viewer, so a tile can show how it changed. Each viewer only
/// ever sees what they themselves were shown before.
fn with_change(engine: &mut Engine<'_>, actor: &Actor, widget: i64, result: &mut Value) {
    let value = result["value"].clone();
    let numeric = value.is_number() || value.get("amount").is_some();
    if !numeric {
        return;
    }
    let _ = engine.client.execute(
        "INSERT INTO sepia.widget_values (widget_id, viewer, day, value) VALUES ($1, $2, current_date, $3) ON CONFLICT DO NOTHING",
        &[&widget, &actor.id, &value],
    );
    for days in [30_i32, 7] {
        if let Ok(Some(row)) = engine.client.query_opt(
            "SELECT value, current_date - day FROM sepia.widget_values
             WHERE widget_id = $1 AND viewer = $2 AND day <= current_date - $3 ORDER BY day DESC LIMIT 1",
            &[&widget, &actor.id, &days],
        ) {
            result["earlier"] = json!({ "value": row.get::<_, Value>(0), "days": row.get::<_, i32>(1) });
        }
    }
}

/// A board, with every widget run again now, at the person's clearance. A widget the model no longer supports says
/// why, and the rest still show. A board about a type shows the record it's opened on.
pub fn read(engine: &mut Engine<'_>, actor: &Actor, which: &str, about: Option<&str>) -> Value {
    board(engine, actor, which, about, true)
}

/// A board's layout without running its widgets, so a screen can show it at once and run each on its own.
pub fn layout(engine: &mut Engine<'_>, actor: &Actor, which: &str, about: Option<&str>) -> Value {
    board(engine, actor, which, about, false)
}

/// One widget's read, run now at the person's clearance, on the record its board is opened on, if any.
pub fn widget(engine: &mut Engine<'_>, actor: &Actor, widget: i64, about: Option<&str>) -> Value {
    if !may_read_widget(&mut engine.client, &actor.id, widget) {
        return refused("not_found", "There's no such widget, or it isn't shared with you.");
    }
    let Ok(row) = engine.client.query_one(
        "SELECT w.kind, w.source, d.about_type, w.writer_level, w.writer_compartments, d.owner FROM sepia.widgets w JOIN sepia.dashboards d ON d.id = w.dashboard_id WHERE w.id = $1",
        &[&widget],
    ) else {
        return refused("failed", "The widget couldn't be read.");
    };
    let (kind, source, about_type): (String, Value, Option<String>) = (row.get(0), row.get(1), row.get(2));
    let (writer_level, writer_compartments) = stamp(&mut engine.client, &engine.compiled.ontology.levels, &row.get::<_, String>(5), row.get(3), row.get(4));
    if withheld(engine, actor, &Written { writer_level, writer_compartments: &writer_compartments, kind: &kind, source: &source }) {
        return refused("withheld", WITHHELD_REFUSAL);
    }
    // A record it's opened on has to be one of the board's type, and one the person may read.
    if let Some(object) = about {
        if about_type.as_deref() != object.split_once('/').map(|(t, _)| t) {
            return refused("wrong_type", "This board isn't about that kind of record.");
        }
        if engine.call(actor, "titles", &json!({ "objects": [object] }))["titles"].get(object).is_none() {
            return refused("not_found", "There's no such record, or you can't read it.");
        }
    }
    let stamp = if cacheable(&kind) { data_stamp(engine) } else { None };
    let viewer = viewer_key(actor);
    let place = about.unwrap_or_default();
    let kept = stamp.as_ref().and_then(|stamp| {
        engine
            .client
            .query_opt("SELECT result FROM sepia.widget_cache WHERE widget_id = $1 AND viewer = $2 AND about = $3 AND stamp = $4", &[&widget, &viewer, &place, stamp])
            .ok()
            .flatten()
            .map(|r| r.get::<_, Value>(0))
    });
    let result = match kept {
        // A kept result is a read like any other, so it goes on the record, though it doesn't run again.
        Some(kept) => {
            let args = json!({ "widget": widget, "about": about, "kept": true });
            if engine.log_line(actor, "widget", &args, "ok").is_err() {
                return refused("audit_failed", "This read couldn't be put on the record, so it isn't shown. Tell whoever runs Sepia.");
            }
            kept
        }
        None => {
            let fresh = run(engine, actor, &kind, &source, about);
            if let (Some(stamp), None) = (&stamp, fresh.get("error")) {
                let _ = engine.client.execute(
                    "INSERT INTO sepia.widget_cache (widget_id, viewer, about, stamp, result) VALUES ($1, $2, $3, $4, $5)
                     ON CONFLICT (widget_id, viewer, about) DO UPDATE SET stamp = EXCLUDED.stamp, result = EXCLUDED.result, made_at = now()",
                    &[&widget, &viewer, &place, stamp, &fresh],
                );
            }
            fresh
        }
    };
    let mut result = result;
    if kind == "number" && about.is_none() {
        with_change(engine, actor, widget, &mut result);
    }
    json!({ "id": widget, "result": result })
}

fn board(engine: &mut Engine<'_>, actor: &Actor, which: &str, about: Option<&str>, run_widgets: bool) -> Value {
    if let Some(no) = people_only(actor) {
        return no;
    }
    let Ok(Some((id, mine, can_edit))) = access(engine, actor, which) else { return refused("not_found", "There's no such dashboard, or it isn't shared with you.") };
    let Ok(head) = engine.client.query_one("SELECT title, is_home, about_type, owner, writer_level, writer_compartments FROM sepia.dashboards WHERE id = $1", &[&id]) else {
        return refused("failed", "The dashboard couldn't be read.");
    };
    let about_type: Option<String> = head.get(2);
    let mut about_record = Value::Null;
    let about = match (&about_type, about) {
        (Some(ty), Some(object)) => {
            if object.split_once('/').map(|(t, _)| t) != Some(ty.as_str()) {
                return refused("wrong_type", "This board isn't about that kind of record.");
            }
            let titles = engine.call(actor, "titles", &json!({ "objects": [object] }));
            let Some(title) = titles["titles"].get(object).cloned() else { return refused("not_found", "There's no such record, or you can't read it.") };
            about_record = json!({ "object": object, "title": title });
            Some(object)
        }
        _ => None,
    };
    let Ok(rows) = engine.client.query(
        "SELECT id, title, kind, source, wide, width, writer_level, writer_compartments FROM sepia.widgets WHERE dashboard_id = $1 ORDER BY position, id",
        &[&id],
    ) else {
        return refused("failed", "The dashboard couldn't be read.");
    };
    let owner: String = head.get(3);
    let mut charts = Vec::new();
    for row in rows {
        let (widget, kind, source): (i64, String, Value) = (row.get(0), row.get(2), row.get(3));
        let (writer_level, compartments) = stamp(&mut engine.client, &engine.compiled.ontology.levels, &owner, row.get(6), row.get(7));
        let width = row.get::<_, Option<i32>>(5).unwrap_or(if row.get::<_, bool>(4) { 12 } else { default_width(&kind) });
        let written = Written { writer_level, writer_compartments: &compartments, kind: &kind, source: &source };
        if withheld(engine, actor, &written) {
            charts.push(json!({ "id": widget, "kind": kind, "width": width, "wide": width >= 12, "withheld": true, "title": WITHHELD_TITLE }));
            continue;
        }
        let title = shown_title(actor, &written, row.get::<_, String>(1));
        // A viewer not cleared for its writer gets the read rebuilt from what `withheld` checked: its tool and the
        // arguments it found to be model names they may read.
        let sent = if sees_title(actor, writer_level, &compartments) { source.clone() } else { json!({ "tool": source["tool"], "args": source["args"] }) };
        let mut chart = json!({ "id": widget, "title": title, "kind": kind, "source": sent, "width": width, "wide": width >= 12 });
        if !sees_title(actor, writer_level, &compartments) {
            // Its title was made from the read, and renaming it would be refused, so the screen doesn't offer it.
            chart["title_made"] = json!(true);
        }
        if run_widgets {
            let mut result = run(engine, actor, &kind, &source, about);
            if kind == "number" && about.is_none() {
                with_change(engine, actor, widget, &mut result);
            }
            chart["result"] = result;
        }
        charts.push(chart);
    }
    let (board_level, board_compartments) = stamp(&mut engine.client, &engine.compiled.ontology.levels, &owner, head.get(4), head.get(5));
    let title = board_title(actor, &owner, board_level, &board_compartments, head.get::<_, String>(0));
    // Who it's shared with, for its owner only, as a list's owner sees who has their list, and its embeds.
    let shared = if mine && !head.get::<_, bool>(1) { shares(engine, actor, &id.to_string())["shares"].clone() } else { Value::Null };
    let embeds = if mine && !head.get::<_, bool>(1) { embeds_of(engine, id) } else { Value::Null };
    json!({
        "shares": shared,
        "embeds": embeds,
        "digests": digests_of(engine, actor, id, mine),
        "id": id,
        "title": title,
        "home": head.get::<_, bool>(1) && mine,
        "mine": mine,
        "can_edit": can_edit,
        "owner": owner,
        // The type a board is about is the model's name for it, so only someone who may read that type is told it.
        "about_type": about_type.as_deref().filter(|ty| engine.can_read_type(actor, ty)),
        "about": about_record,
        "charts": charts,
    })
}

/// A board's embeds that still work, for its owner. Their secrets aren't kept, so only what each was made for shows.
fn embeds_of(engine: &mut Engine<'_>, board: i64) -> Value {
    let rows = engine
        .client
        .query("SELECT id, level, made_by, made_at::text FROM sepia.embeds WHERE board_id = $1 AND stopped_at IS NULL ORDER BY id", &[&board])
        .unwrap_or_default();
    let levels = &engine.compiled.ontology.levels;
    json!(rows
        .iter()
        .map(|r| json!({ "id": r.get::<_, i64>(0), "level": levels.get(r.get::<_, i32>(1) as usize), "made_by": r.get::<_, String>(2), "made_at": r.get::<_, String>(3) }))
        .collect::<Vec<_>>())
}

/// Who gets a board's weekly digest: everyone, for its owner, and otherwise only whether the viewer does.
pub(crate) fn digests_of(engine: &mut Engine<'_>, actor: &Actor, board: i64, mine: bool) -> Value {
    let rows = engine
        .client
        .query(
            "SELECT id, person, set_by, set_at::text FROM sepia.digests WHERE kind = 'board' AND item = $1 AND ($2 OR person = $3) ORDER BY id",
            &[&board, &mine, &actor.id],
        )
        .unwrap_or_default();
    json!(rows
        .iter()
        .map(|r| json!({ "id": r.get::<_, i64>(0), "person": r.get::<_, String>(1), "set_by": r.get::<_, String>(2), "set_at": r.get::<_, String>(3) }))
        .collect::<Vec<_>>())
}

/// Whether a read's result can be drawn as this kind of widget. An analysis is a number by its whole, a table or bars
/// by its breakdown, a table too when it's pivoted, and a line over time.
fn fits(kind: &str, result: &Value) -> bool {
    if result["counts_only_what_you_may_read"] == true && result.get("measure").is_some() {
        return match kind {
            "number" => result.get("total").is_some() || result["withheld"] == true,
            "table" | "bars" => result["groups"].is_array(),
            "line" => result["over_time"].is_object(),
            _ => false,
        };
    }
    match kind {
        "number" => result.get("value").is_some() || result.get("total").is_some(),
        "bars" | "line" => result["groups"].is_array(),
        "table" => result["records"].is_array() || result["flags"].is_array(),
        "records" => result["records"].is_array(),
        "flags" => result["flags"].is_array() || result["counts"].is_array(),
        "decisions" => result["runs"].is_array() || result["choices"].is_array(),
        "graph" => result["links"].is_array(),
        "heading" => true,
        _ => false,
    }
}

/// Adds a widget, after its read has run once, so one that can't be drawn, or that the person can't run, is refused
/// here instead of showing up broken. A widget about the board's record runs on the record it was made on, if any.
#[allow(clippy::too_many_arguments)]
fn add_with_session(engine: &mut Engine<'_>, actor: &Actor, dashboard: i64, kind: &str, title: &str, source: &Value, width: Option<i32>, about: Option<&str>, session_id: Option<i64>) -> Value {
    add_checked(engine, actor, dashboard, kind, title, source, width, about, true, session_id)
}

#[allow(clippy::too_many_arguments)]
fn add_checked(engine: &mut Engine<'_>, actor: &Actor, dashboard: i64, kind: &str, title: &str, source: &Value, width: Option<i32>, about: Option<&str>, run_first: bool, session_id: Option<i64>) -> Value {
    if !KINDS.contains(&kind) {
        return refused("bad_kind", "That isn't a kind of widget.");
    }
    if title.chars().count() > LONGEST_TITLE || (title.is_empty() && kind != "heading") {
        return refused("bad_title", format!("A widget needs a title of at most {LONGEST_TITLE} characters."));
    }
    // Only the tool and its arguments are kept: nothing else beside them is ever read, so nothing else is stored.
    let source = if kind == "heading" { json!({ "tool": "none", "args": {} }) } else { json!({ "tool": source["tool"], "args": source["args"] }) };
    if kind != "heading" {
        let tool = source["tool"].as_str().unwrap_or_default();
        if !READS.contains(&tool) || !source["args"].is_object() {
            return refused("not_a_read", "A widget is made of one read: a metric, a query, the flags, the proposals, the Decisions queue, a graph or an analysis.");
        }
        if run_first && (about.is_some() || !mentions_record(&source["args"])) {
            let result = run(engine, actor, kind, &source, about);
            if let Some(message) = result.get("error").and(result["message"].as_str()) {
                return refused("doesnt_run", format!("This can't be added, because it doesn't run: {message}"));
            }
            if !fits(kind, &result) {
                return refused("doesnt_fit", "This read can't be drawn that way. A single number is a number, groups are bars or a line, and records are a list.");
            }
        }
    }
    let width = width.filter(|w| WIDTHS.contains(w)).unwrap_or(default_width(kind));
    let (level, compartments) = writer(actor);
    // Only the read itself is kept, never what it gave, so a widget always shows what its viewer may read now.
    engine.logged_change(actor, "dashboards.pin", &json!({ "dashboard": dashboard, "kind": kind, "title": title }), |engine| {
        let row = engine.client.query_one(
            "INSERT INTO sepia.widgets (dashboard_id, position, title, kind, source, wide, width, writer_level, writer_compartments, session_id)
             VALUES ($1, COALESCE((SELECT max(position) + 1 FROM sepia.widgets WHERE dashboard_id = $1), 0), $2, $3, $4, $5, $6, $7, $8, $9) RETURNING id",
            &[&dashboard, &title, &kind, &source, &(width >= 12), &width, &level, &compartments, &session_id],
        );
        match row {
            Ok(row) => json!({ "pinned": row.get::<_, i64>(0), "dashboard": dashboard }),
            Err(_) => refused("failed", "The widget couldn't be added."),
        }
    })
}

pub fn pin(engine: &mut Engine<'_>, actor: &Actor, body: &Value) -> Value {
    if let Some(no) = people_only(actor) {
        return no;
    }
    let which = match &body["dashboard"] {
        Value::Number(n) => n.to_string(),
        Value::String(s) => s.clone(),
        _ => "home".to_string(),
    };
    let Ok(Some((dashboard, _, true))) = access(engine, actor, &which) else { return refused("not_found", "There's no such dashboard, or you can't change it.") };
    let kind = body["kind"].as_str().unwrap_or_default();
    let title = body["title"].as_str().unwrap_or_default().trim();
    let width = body["width"].as_i64().map(|w| w as i32);
    let session_id = body["session_id"].as_i64();
    add_with_session(engine, actor, dashboard, kind, title, &body["source"], width, body["about"].as_str(), session_id)
}

/// The widgets a board starts with, made from the model alone, so they read the same for any business: what waits on
/// the person, the open flags, how many of each type there are, and a chart for each question the model was written to
/// answer that one of its metrics does. Each one runs first, at the person's clearance, and one that doesn't is left out.
fn seed(engine: &mut Engine<'_>, actor: &Actor, dashboard: i64, home: bool) -> usize {
    // The starters come from the compiled model, so each is a read that works. Running every one first would make a
    // new home as slow as its slowest metric, so only whether the person may read each is checked, from the model.
    let mut made = 0;
    let mut try_add = |engine: &mut Engine<'_>, kind: &str, title: &str, source: Value, width: i32, try_first: bool| {
        // A read of records is tried first, briefly, so a slow or empty one is left out rather than loading for ever.
        if try_first {
            let tried = timed(engine, actor, source["tool"].as_str().unwrap_or_default(), &source["args"], STARTER_LIMIT_SECONDS);
            if tried.get("error").is_some() || !fits(kind, &tried) {
                return;
            }
        }
        if add_checked(engine, actor, dashboard, kind, title, &source, Some(width), None, false, None).get("error").is_none() {
            made += 1;
        }
    };
    if home {
        try_add(engine, "decisions", "Needs a decision", json!({ "tool": "proposals", "args": { "state": "waiting" } }), 6, false);
        try_add(engine, "flags", "Open signals", json!({ "tool": "flags", "args": { "counts": true } }), 6, false);
    }
    let ontology = &engine.compiled.ontology;
    let mut flagged = Vec::new();
    let mut charts = Vec::new();
    for (ty, t) in &ontology.object_types {
        if !actor.clearance.covers(&engine.checker.read_need(ty)) {
            continue;
        }
        // How many records each flag rule holds open: a number that matters, and one that should go down.
        for (rule, r) in &t.rules {
            if r.kind == "flag" {
                flagged.push((format!("{} {}", words(ty), words(rule).to_lowercase()), json!({ "tool": "query", "args": { "type": ty, "flagged": rule, "limit": 1, "fields": [] } })));
            }
        }
        for test in &t.tests {
            if charts.len() >= MOST_STARTERS {
                break;
            }
            // The metric a question uses, on this type, and the first property or one link it names, to group by.
            let local = |name: &str| name.strip_prefix(&format!("{ty}.")).unwrap_or(name).to_string();
            let Some(metric) = test.uses.iter().map(|u| local(u)).find(|u| t.functions.get(u).is_some_and(|f| f.over == "set")) else { continue };
            if !actor.clearance.covers(&engine.checker.member_need(ty, &metric)) {
                continue;
            }
            let group = test.uses.iter().map(|u| local(u)).find(|u| {
                (t.properties.get(u).is_some_and(|p| p.ty != "money" && p.ty != "text") || t.links.get(u).is_some_and(|l| l.cardinality == "one"))
                    && actor.clearance.covers(&engine.checker.member_need(ty, u))
            });
            let mut args = json!({ "name": format!("{ty}.{metric}") });
            if let Some(group) = &group {
                args["group_by"] = json!(group);
            }
            let kind = if group.is_some() { "bars" } else { "number" };
            charts.push((kind, test.question.clone(), json!({ "tool": "metric", "args": args })));
        }
    }
    for (title, source) in flagged.into_iter().take(4) {
        try_add(engine, "number", &title, source, 3, true);
    }
    for (kind, title, source) in charts {
        let width = if kind == "number" { 3 } else { 6 };
        try_add(engine, kind, &title, source, width, true);
    }
    made
}

/// Adds the starter widgets to a board the person may change.
pub fn starter(engine: &mut Engine<'_>, actor: &Actor, which: &str) -> Value {
    if let Some(no) = people_only(actor) {
        return no;
    }
    let Ok(Some((dashboard, _, true))) = access(engine, actor, which) else { return refused("not_found", "There's no such dashboard, or you can't change it.") };
    let home = engine.client.query_opt("SELECT 1 FROM sepia.dashboards WHERE id = $1 AND is_home", &[&dashboard]).ok().flatten().is_some();
    let added = seed(engine, actor, dashboard, home);
    let _ = engine.log_line(actor, "dashboards.starter", &json!({ "dashboard": dashboard, "added": added }), "ok");
    json!({ "added": added })
}

/// Removes a widget, or moves it, resizes it, or renames it. Only on boards the person may change.
pub fn arrange(engine: &mut Engine<'_>, actor: &Actor, widget: i64, body: &Value) -> Value {
    engine.logged_change(actor, "dashboards.arrange", &asked("widget", json!(widget), body), |engine| arrange_checked(engine, actor, widget, body))
}

fn arrange_checked(engine: &mut Engine<'_>, actor: &Actor, widget: i64, body: &Value) -> Value {
    if let Some(no) = people_only(actor) {
        return no;
    }
    let Ok(Some(row)) = engine.client.query_opt("SELECT dashboard_id FROM sepia.widgets WHERE id = $1", &[&widget]) else {
        return refused("not_found", "There's no such widget, or you can't change it.");
    };
    let dashboard: i64 = row.get(0);
    let Ok(Some((_, _, true))) = access(engine, actor, &dashboard.to_string()) else { return refused("not_found", "There's no such widget, or you can't change it.") };
    // A widget has one writer for its title and its read. Renaming it makes the renamer its writer, so someone not
    // cleared for its writer can't, or its read's arguments, written by someone cleared higher, would reach them.
    if body.get("title").is_some() {
        let Ok(written) = engine.client.query_one(
            "SELECT w.writer_level, w.writer_compartments, w.kind, d.owner FROM sepia.widgets w JOIN sepia.dashboards d ON d.id = w.dashboard_id WHERE w.id = $1",
            &[&widget],
        ) else {
            return refused("failed", "The widget couldn't be read, so nothing was changed. Try again in a minute.");
        };
        // The same title a widget may be pinned with: some words, and none at all only for a heading.
        let title = body["title"].as_str().map(str::trim).unwrap_or_default();
        if title.chars().count() > LONGEST_TITLE || (title.is_empty() && written.get::<_, String>(2) != "heading") {
            return refused("bad_title", format!("A widget needs a title of at most {LONGEST_TITLE} characters."));
        }
        let (level, compartments) = stamp(&mut engine.client, &engine.compiled.ontology.levels, &written.get::<_, String>(3), written.get(0), written.get(1));
        if !sees_title(actor, level, &compartments) {
            return refused("made_by_someone_cleared_higher", "This chart was made by someone cleared for more than you, so it can't be renamed by you. Remove it and pin your own instead.");
        }
    }
    let done: Result<Value, postgres::Error> = (|| {
        if body["remove"] == true {
            engine.client.execute("DELETE FROM sepia.widgets WHERE id = $1", &[&widget])?;
            return Ok(json!({ "removed": widget }));
        }
        if let Some(wide) = body["wide"].as_bool() {
            let width = if wide { 12 } else { 6 };
            engine.client.execute("UPDATE sepia.widgets SET wide = $2, width = $3 WHERE id = $1", &[&widget, &wide, &width])?;
        }
        if let Some(width) = body["width"].as_i64().map(|w| w as i32).filter(|w| WIDTHS.contains(w)) {
            engine.client.execute("UPDATE sepia.widgets SET width = $2, wide = $3 WHERE id = $1", &[&widget, &width, &(width >= 12)])?;
        }
        if let Some(title) = body["title"].as_str().map(str::trim).filter(|t| t.chars().count() <= LONGEST_TITLE) {
            let (level, compartments) = writer(actor);
            engine.client.execute("UPDATE sepia.widgets SET title = $2, writer_level = $3, writer_compartments = $4 WHERE id = $1", &[&widget, &title, &level, &compartments])?;
        }
        // Moving takes it out of the order and puts it back at its new place, and the order is written again.
        let rows = engine.client.query("SELECT id FROM sepia.widgets WHERE dashboard_id = $1 ORDER BY position, id", &[&dashboard])?;
        let mut order: Vec<i64> = rows.iter().map(|r| r.get(0)).collect();
        if let Some(here) = order.iter().position(|id| *id == widget) {
            let there = match (body["move"].as_i64(), body["position"].as_i64()) {
                (Some(step), _) if step == -1 || step == 1 => Some(here as i64 + step),
                (_, Some(place)) => Some(place),
                _ => None,
            };
            if let Some(there) = there {
                let there = there.clamp(0, order.len() as i64 - 1) as usize;
                let moved = order.remove(here);
                order.insert(there, moved);
                for (place, id) in order.iter().enumerate() {
                    engine.client.execute("UPDATE sepia.widgets SET position = $2 WHERE id = $1", &[id, &(place as i32)])?;
                }
            }
        }
        Ok(json!({ "arranged": widget }))
    })();
    done.unwrap_or_else(|_| refused("failed", "The widget couldn't be changed."))
}

/// Who a board is shared with. Only its owner sees this.
pub fn shares(engine: &mut Engine<'_>, actor: &Actor, which: &str) -> Value {
    let Ok(Some((dashboard, true, _))) = access(engine, actor, which) else { return refused("not_found", "There's no such dashboard, or it isn't yours.") };
    match engine.client.query("SELECT id, person, team_id, can_edit FROM sepia.shares WHERE kind = 'board' AND item = $1 ORDER BY id", &[&dashboard]) {
        Ok(rows) => json!({
            "board": dashboard,
            "shares": rows.iter().map(|r| json!({
                "id": r.get::<_, i64>(0),
                "person": r.get::<_, Option<String>>(1),
                "team": r.get::<_, Option<String>>(2),
                "can_edit": r.get::<_, bool>(3),
            })).collect::<Vec<_>>()
        }),
        Err(_) => refused("failed", "The shares couldn't be read. Try again in a minute."),
    }
}

/// Shares a board with a person or a team, or stops sharing it. Only its owner can, and never their home. Sharing it
/// again with someone it's shared with only changes whether they may change it.
pub fn share(engine: &mut Engine<'_>, actor: &Actor, which: &str, body: &Value) -> Value {
    home_made_first(engine, actor, which);
    engine.logged_change(actor, "dashboards.share", &asked("board", json!(which), body), |engine| share_checked(engine, actor, which, body))
}

/// Shares a board as [`share`] does, inside a call that's already on the audit log, such as the `share` tool.
pub(crate) fn share_checked(engine: &mut Engine<'_>, actor: &Actor, which: &str, body: &Value) -> Value {
    if let Some(no) = people_only(actor) {
        return no;
    }
    let Ok(Some((dashboard, true, _))) = access(engine, actor, which) else { return refused("not_found", "There's no such dashboard, or it isn't yours.") };
    if engine.client.query_opt("SELECT 1 FROM sepia.dashboards WHERE id = $1 AND is_home", &[&dashboard]).ok().flatten().is_some() {
        return refused("home_is_yours", "A home board is your own. Share another board instead.");
    }
    if let Some(share) = body["remove"].as_i64() {
        return match engine.client.execute("DELETE FROM sepia.shares WHERE id = $1 AND kind = 'board' AND item = $2", &[&share, &dashboard]) {
            Ok(1) => json!({ "removed": share }),
            _ => refused("not_found", "There's no such share."),
        };
    }
    let can_edit = body["can_edit"].as_bool().unwrap_or(false);
    let (person, team) = (body["person"].as_str().map(str::trim).filter(|p| !p.is_empty()), body["team"].as_str().map(str::trim).filter(|t| !t.is_empty()));
    let found = match (person, team) {
        (Some(p), None) if p != actor.id => engine.client.query_opt("SELECT 1 FROM sepia.actors WHERE id = $1 AND kind = 'person'", &[&p]).ok().flatten().is_some(),
        (None, Some(t)) => engine.client.query_opt("SELECT 1 FROM sepia.teams WHERE id = $1", &[&t]).ok().flatten().is_some(),
        _ => false,
    };
    if !found {
        return refused("not_found", "There's no such person or team to share with.");
    }
    let done: Result<(), postgres::Error> = (|| {
        let changed = engine.client.execute(
            "UPDATE sepia.shares SET can_edit = $4 WHERE kind = 'board' AND item = $1 AND COALESCE(person, '') = COALESCE($2, '') AND COALESCE(team_id, '') = COALESCE($3, '')",
            &[&dashboard, &person, &team, &can_edit],
        )?;
        if changed == 0 {
            engine.client.execute(
                "INSERT INTO sepia.shares (kind, item, person, team_id, shared_by, can_edit) VALUES ('board', $1, $2, $3, $4, $5)",
                &[&dashboard, &person, &team, &actor.id, &can_edit],
            )?;
        }
        Ok(())
    })();
    match done {
        Ok(()) => shares(engine, actor, which),
        Err(_) => refused("failed", "The board couldn't be shared. Try again in a minute."),
    }
}

/// Whether the person may read a widget: it's on a board they own or one shared with them.
pub fn may_read_widget(client: &mut postgres::Client, actor: &str, widget: i64) -> bool {
    client
        .query_opt(
            &format!("SELECT 1 FROM sepia.widgets w JOIN sepia.dashboards d ON d.id = w.dashboard_id WHERE w.id = $1 AND (d.owner = $2 OR {})", shared_with(2)),
            &[&widget, &actor],
        )
        .ok()
        .flatten()
        .is_some()
}

/// The record a board is opened on, put into a widget's arguments, for saving a chart as a file.
pub fn about_args(args: &Value, about: Option<&str>) -> Value {
    match about {
        Some(object) => with_record(args, object),
        None => args.clone(),
    }
}
