//! The tools an agent, the copilot or an outside MCP client is shown. They start small and grow as it discovers the
//! model, so a model has room to think, and its tools are a picture of what it knows.
//!
//! Everyone starts with the core: `orient`, `search_model`, `search`, `read`, `work`, `report_gap` to say what it
//! needed and couldn't find in the model, and, for whoever may ask a person for something, `open_work`. When it discovers a type, by reading one of its records, following a link to one, or
//! asking `orient` about it, it gains that type's own tools, made from the model:
//! - `find_<Type>`, with a filter for each value it may read, so it asks for `is_overdue: true` and a customer instead
//!   of writing an expression;
//! - `measure_<Type>`, for the type's measures;
//! - `<Type>_<action>` for each action on it that it may run, with typed parameters and the approval it needs.
//!
//! With the first type it discovers come the tools that follow from having a record: following links, checking a run,
//! and, for an agent, noting and coming back to a record and keeping its work up to date.
//!
//! A type it may not read never becomes a tool, and asking for one by name is refused the same way as a tool that
//! doesn't exist. A type's tools are only another way to call `query`, `metric` and `run_action`: each is turned into
//! one of those before it runs (see `resolve`), so it goes through the same guard and onto the audit log as the call
//! it stands for. The general tools a type's tools stand in for aren't offered any more, but still answer through the
//! same guard, so an older session carries on.

use crate::actors::Actor;
use crate::engine::{Engine, Refusal};
use crate::tools;
use serde_json::{Map, Value, json};

/// Who the tools are for: Sepia's own agents, the copilot, or a client over MCP.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Surface {
    Agent,
    Copilot,
    Mcp,
}

/// What everyone starts with: orient, search the model, search records, read a record, see its work, ask a person, and
/// say what it needed and couldn't find in the model.
pub const CORE: [&str; 7] = ["orient", "search_model", "search", "read", "work", "open_work", "report_gap"];

/// What only a person's own eyes may do: decide, settle a run that came back unknown, close a flag, and give an agent
/// room to act alone, which stands in for deciding each of its runs, and accept what was
/// read from a dropped PDF, which makes a record of what a model may have read. A person's
/// token over MCP is a client, often a model, working for them, and a model working for a person isn't their eyes, so
/// these are left out of a person's MCP tools, and refused if called there (see `Engine::call`).
pub const EYES_ONLY: [&str; 8] = ["decide", "decide_batch", "settle", "close_flag", "give_room", "start_erasure", "decide_erasure", "make_from_file"];

/// What comes with the first type discovered: following links from a record, checking a run, raising a flag, and an
/// agent's own memory of a record and its work. Each surface gets those it may use.
const FOLLOWING: [&str; 15] = ["linked", "neighbourhood", "path", "proposal", "flag", "note", "check_again", "update_work", "hand_over", "ask_person", "documents", "search_documents", "read_document", "open_file", "thread"];

/// The longest name a model's endpoint takes for a tool.
const LONGEST_NAME: usize = 64;

/// One of a type's own tools, by its name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Grown {
    Find(String),
    Measure(String),
    Act(String, String),
}

impl Grown {
    pub fn ty(&self) -> &str {
        match self {
            Grown::Find(ty) | Grown::Measure(ty) | Grown::Act(ty, _) => ty,
        }
    }
}

/// The type's tool a name stands for, if it's one. It says nothing about whether the actor may use it.
pub fn grown(engine: &Engine<'_>, name: &str) -> Option<Grown> {
    let types = &engine.compiled.ontology.object_types;
    if let Some(ty) = name.strip_prefix("find_").filter(|ty| types.contains_key(*ty)) {
        return Some(Grown::Find(ty.to_string()));
    }
    if let Some(ty) = name.strip_prefix("measure_").filter(|ty| types.contains_key(*ty)) {
        return Some(Grown::Measure(ty.to_string()));
    }
    types.iter().find_map(|(ty, t)| {
        let action = name.strip_prefix(ty.as_str())?.strip_prefix('_')?;
        t.actions.contains_key(action).then(|| Grown::Act(ty.clone(), action.to_string()))
    })
}

/// Whether an actor is a model answering a person, which only reads.
fn reads_only(actor: &Actor) -> bool {
    actor.kind == "person" && actor.via.is_some()
}

fn may(engine: &Engine<'_>, actor: &Actor, ty: &str, member: &str) -> bool {
    actor.clearance.covers(&engine.checker.member_need(ty, member))
}

/// Every definition a surface may be shown, by name, in the order the toolkit lists them.
fn available(actor: &Actor, surface: Surface) -> Vec<Value> {
    let mut all = match surface {
        Surface::Mcp => tools::definitions_for(&actor.kind),
        Surface::Agent | Surface::Copilot => tools::definitions(),
    };
    if surface == Surface::Agent
        && let (Some(list), Value::Array(more)) = (all.as_array_mut(), tools::agent_definitions())
    {
        list.extend(more);
    }
    all.as_array().cloned().unwrap_or_default()
}

/// The tools shown to an actor that has discovered `known`, in a fixed order: the core first, then what follows from
/// a first discovery, then each type's tools in the order it discovered them. So what's shown only ever grows at its
/// end, and the start stays the same from one turn to the next. Each is `{name, description, inputSchema}`.
pub fn listed(engine: &Engine<'_>, actor: &Actor, known: &[String], surface: Surface) -> Vec<Value> {
    let all = available(actor, surface);
    let named = |name: &str| all.iter().find(|t| t["name"] == name).cloned();
    let mut out: Vec<Value> = CORE.iter().filter(|name| !(surface == Surface::Copilot && **name == "open_work")).filter_map(|name| named(name)).collect();
    // A person's own tools, such as their queue, are theirs from the start, not something they discover.
    if surface == Surface::Mcp && actor.kind == "person" {
        let general = tools::definitions();
        out.extend(all.iter().filter(|t| !general.as_array().is_some_and(|g| g.iter().any(|d| d["name"] == t["name"]))).cloned());
        out.retain(|t| !t["name"].as_str().is_some_and(|n| EYES_ONLY.contains(&n)));
    }
    let known: Vec<&String> = known.iter().filter(|ty| engine.can_read_type(actor, ty)).collect();
    if !known.is_empty() {
        for name in FOLLOWING {
            // Opening a file only keeps what was read, at the file's level, so the copilot may (see `reason::FILE_TOOL`).
            if surface == Surface::Copilot && crate::acting::writes(name, &json!({})) && name != "open_file" {
                continue;
            }
            if let Some(tool) = named(name) {
                out.push(tool);
            }
        }
    }
    for ty in known {
        out.extend(type_tools(engine, actor, ty, surface));
    }
    out
}

/// The names of a type's tools an actor is given when it discovers the type. None, if it can't read the type.
pub fn type_tool_names(engine: &Engine<'_>, actor: &Actor, ty: &str, surface: Surface) -> Vec<String> {
    type_tools(engine, actor, ty, surface).iter().filter_map(|t| t["name"].as_str().map(str::to_string)).collect()
}

/// A type's own tools, as this actor may use them: none, if it can't read the type.
pub fn type_tools(engine: &Engine<'_>, actor: &Actor, ty: &str, surface: Surface) -> Vec<Value> {
    let Some(t) = engine.compiled.ontology.object_types.get(ty) else { return Vec::new() };
    if !engine.can_read_type(actor, ty) || ty.len() + "measure_".len() > LONGEST_NAME {
        return Vec::new();
    }
    let mut out = vec![find_definition(engine, actor, ty), measure_definition(engine, actor, ty)];
    if surface != Surface::Copilot && !reads_only(actor) {
        for name in t.actions.keys() {
            if actor.clearance.covers(&engine.run_need(ty, name)) && ty.len() + 1 + name.len() <= LONGEST_NAME {
                out.push(action_definition(engine, actor, ty, name, surface));
            }
        }
    }
    out
}

/// The types a call discovers: the type of a record it read, a type a link it followed leads to, the type it asked
/// `orient` about, and the type a type's tool or a general tool is about. Only types the actor may read, and none for a
/// call that was refused.
pub fn discovered(engine: &Engine<'_>, actor: &Actor, tool: &str, args: &Value, result: &Value) -> Vec<String> {
    if result.get("error").is_some() {
        return Vec::new();
    }
    let type_of = |object: Option<&str>| object.and_then(|o| o.split_once('/')).map(|(ty, _)| ty.to_string());
    let found: Vec<Option<String>> = match tool {
        "read" | "open" | "neighbourhood" | "run_action" | "prepare_action" => vec![type_of(args["object"].as_str()).or_else(|| args["type"].as_str().map(str::to_string))],
        "path" => vec![type_of(args["from"].as_str()), type_of(args["to"].as_str())],
        "orient" | "query" => vec![args["type"].as_str().map(str::to_string)],
        "metric" => vec![args["name"].as_str().and_then(|n| n.split_once('.')).map(|(ty, _)| ty.to_string())],
        "linked" => {
            let from = type_of(args["object"].as_str());
            let link = args["link"].as_str().unwrap_or_default();
            let to = from.and_then(|ty| match engine.checker.member(&ty, link) {
                sepia_ontology::check::Mem::One(to) | sepia_ontology::check::Mem::Many(to) => Some(to.to_string()),
                _ => engine.compiled.ontology.object_types.get(&ty)?.functions.get(link)?.of.clone(),
            });
            // A link the actor can't read comes back withheld, and leads nowhere.
            vec![to.filter(|_| result.get("value").is_none_or(|v| v.get("withheld").is_none()))]
        }
        _ => vec![grown(engine, tool).map(|g| g.ty().to_string())],
    };
    let mut out: Vec<String> = Vec::new();
    for ty in found.into_iter().flatten() {
        if engine.can_read_type(actor, &ty) && !out.contains(&ty) {
            out.push(ty);
        }
    }
    out
}

// A type's filters

/// What a filter on a type's tool asks of a value.
#[derive(Clone, Debug)]
enum Test {
    /// A yes or no, from a property or a function on the record.
    Is,
    Equals,
    AtLeast,
    AtMost,
    /// A record at the end of a `one` link.
    Record(String),
}

#[derive(Clone, Debug)]
struct Filter {
    param: String,
    member: String,
    /// The value's type in the model, such as date or money.
    ty: String,
    values: Vec<String>,
    test: Test,
    meaning: String,
}

/// The filters a type's tools take, from its values the actor may read: each yes-or-no property and function as
/// itself, an enum or a string by its value, numbers, dates and money from and to, and each `one` link by its record.
fn filters(engine: &Engine<'_>, actor: &Actor, ty: &str) -> Vec<Filter> {
    let Some(t) = engine.compiled.ontology.object_types.get(ty) else { return Vec::new() };
    let mut out: Vec<Filter> = Vec::new();
    let filter = |param: String, member: &str, ty: &str, values: Vec<String>, test: Test, meaning: &str| Filter { param, member: member.to_string(), ty: ty.to_string(), values, test, meaning: meaning.to_string() };
    for (name, p) in &t.properties {
        if !may(engine, actor, ty, name) {
            continue;
        }
        match p.ty.as_str() {
            "boolean" => out.push(filter(name.clone(), name, &p.ty, Vec::new(), Test::Is, &p.meaning)),
            "string" | "enum" => out.push(filter(name.clone(), name, &p.ty, p.values.clone(), Test::Equals, &p.meaning)),
            "integer" | "decimal" | "number" | "date" | "money" => {
                if p.ty != "money" {
                    out.push(filter(name.clone(), name, &p.ty, Vec::new(), Test::Equals, &p.meaning));
                }
                out.push(filter(format!("{name}_at_least"), name, &p.ty, Vec::new(), Test::AtLeast, &format!("At least this. {}", p.meaning)));
                out.push(filter(format!("{name}_at_most"), name, &p.ty, Vec::new(), Test::AtMost, &format!("At most this. {}", p.meaning)));
            }
            // Free text, times and lists aren't filters a tool can make plain. `search` finds words.
            _ => {}
        }
    }
    for (name, f) in &t.functions {
        if f.over != "set" && f.returns == "boolean" && may(engine, actor, ty, name) {
            out.push(filter(name.clone(), name, "boolean", Vec::new(), Test::Is, &f.meaning));
        }
    }
    for (name, l) in &t.links {
        if l.cardinality == "one" && may(engine, actor, ty, name) && engine.can_read_type(actor, &l.to) {
            out.push(filter(name.clone(), name, &l.to, Vec::new(), Test::Record(l.to.clone()), &l.meaning));
        }
    }
    // A name can only mean one thing.
    let mut seen = std::collections::BTreeSet::new();
    out.retain(|f| seen.insert(f.param.clone()));
    out
}

fn filter_schema(filter: &Filter) -> Value {
    let mut schema = match (&filter.test, filter.ty.as_str()) {
        (Test::Is, _) => json!({ "type": "boolean" }),
        (Test::Record(to), _) => json!({ "type": "string", "description": format!("A {to}, written {to}/id.") }),
        (_, "integer") => json!({ "type": "integer" }),
        (_, "decimal" | "number") => json!({ "type": "number" }),
        (_, "date") => json!({ "type": "string", "format": "date", "description": "A date, written 2026-07-01." }),
        (_, "money") => json!({ "type": "object", "properties": { "amount": { "type": "number" }, "currency": { "type": "string" } }, "required": ["amount", "currency"] }),
        (_, "enum") => json!({ "type": "string", "enum": filter.values }),
        _ => json!({ "type": "string" }),
    };
    let described = schema.get("description").and_then(Value::as_str).map(str::to_string);
    let meaning = match described {
        Some(form) if !filter.meaning.is_empty() => format!("{} {form}", filter.meaning),
        Some(form) => form,
        None => filter.meaning.clone(),
    };
    if !meaning.is_empty() {
        schema["description"] = json!(meaning);
    }
    schema
}

/// A string as the model's expressions write it.
fn quoted(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

/// The value given for a filter, as an expression, or why it isn't one.
fn literal(filter: &Filter, value: &Value) -> Result<String, Refusal> {
    let wrong = |form: &str| Refusal::new("bad_filter", format!("`{}` takes {form}.", filter.param), format!("Give `{}` as {form}.", filter.param));
    match (&filter.test, filter.ty.as_str()) {
        (Test::Is, _) => value.as_bool().map(|b| b.to_string()).ok_or_else(|| wrong("true or false")),
        (Test::Record(to), _) => {
            let object = value.as_str().filter(|o| o.split_once('/').is_some_and(|(t, id)| t == to && !id.is_empty())).ok_or_else(|| wrong(&format!("a {to}, written {to}/id")))?;
            Ok(format!("record({})", quoted(object)))
        }
        (_, "integer") => value.as_i64().map(|n| n.to_string()).ok_or_else(|| wrong("a whole number")),
        (_, "decimal" | "number") => value.as_f64().filter(|n| n.is_finite()).map(|n| n.to_string()).ok_or_else(|| wrong("a number")),
        (_, "date") => {
            let date = value.as_str().filter(|d| d.len() == 10 && d.chars().enumerate().all(|(i, c)| if i == 4 || i == 7 { c == '-' } else { c.is_ascii_digit() })).ok_or_else(|| wrong("a date, written 2026-07-01"))?;
            Ok(format!("date({})", quoted(date)))
        }
        (_, "money") => {
            let amount = value["amount"].as_f64().filter(|n| n.is_finite());
            let currency = value["currency"].as_str().filter(|c| c.len() == 3 && c.chars().all(|c| c.is_ascii_uppercase()));
            match (amount, currency) {
                (Some(amount), Some(currency)) => Ok(format!("money({amount}, {})", quoted(currency))),
                _ => Err(wrong("an amount with its currency, as {\"amount\": 5000, \"currency\": \"EUR\"}")),
            }
        }
        (_, "enum") => {
            let given = value.as_str().filter(|v| filter.values.iter().any(|x| x == v)).ok_or_else(|| wrong(&format!("one of {}", filter.values.join(", "))))?;
            Ok(quoted(given))
        }
        _ => value.as_str().map(quoted).ok_or_else(|| wrong("text")),
    }
}

/// The filters given to a type's tool, as one expression on its records. Anything else given is refused, so a
/// mistyped filter never quietly widens what comes back.
fn filter_expression(engine: &Engine<'_>, actor: &Actor, ty: &str, tool: &str, args: &Value, others: &[&str]) -> Result<Option<String>, Refusal> {
    let filters = filters(engine, actor, ty);
    let mut parts = Vec::new();
    for (param, value) in args.as_object().into_iter().flatten() {
        if others.contains(&param.as_str()) || value.is_null() {
            continue;
        }
        let Some(filter) = filters.iter().find(|f| &f.param == param) else {
            return Err(Refusal::new("unknown_filter", format!("`{tool}` has no filter `{param}`."), "Use the filters its definition lists."));
        };
        let value = literal(filter, value)?;
        let member = &filter.member;
        parts.push(match filter.test {
            Test::Is if value == "true" => format!("{member} == true"),
            Test::Is => format!("{member} != true"),
            Test::AtLeast => format!("{member} >= {value}"),
            Test::AtMost => format!("{member} <= {value}"),
            Test::Equals | Test::Record(_) => format!("{member} == {value}"),
        });
    }
    Ok((!parts.is_empty()).then(|| parts.join(" && ")))
}

/// The values a type's tool may name for each record, to sort by or group by: its properties and record functions the
/// actor may read.
fn values_named(engine: &Engine<'_>, actor: &Actor, ty: &str) -> Vec<String> {
    let Some(t) = engine.compiled.ontology.object_types.get(ty) else { return Vec::new() };
    let properties = t.properties.keys().filter(|p| !matches!(t.properties[*p].ty.as_str(), "text"));
    let functions = t.functions.iter().filter(|(_, f)| f.over != "set" && f.returns != "list").map(|(name, _)| name);
    properties.chain(functions).filter(|name| may(engine, actor, ty, name)).cloned().collect()
}

/// What a type's records can be grouped by: its `one` links to types the actor may read, and its yes-or-no, enum and
/// string values.
fn groups(engine: &Engine<'_>, actor: &Actor, ty: &str) -> Vec<String> {
    let Some(t) = engine.compiled.ontology.object_types.get(ty) else { return Vec::new() };
    let links = t.links.iter().filter(|(name, l)| l.cardinality == "one" && may(engine, actor, ty, name) && engine.can_read_type(actor, &l.to)).map(|(name, _)| name.clone());
    let values = t.properties.iter().filter(|(name, p)| matches!(p.ty.as_str(), "boolean" | "enum" | "string") && may(engine, actor, ty, name)).map(|(name, _)| name.clone());
    links.chain(values).collect()
}

/// The type's measures the actor may read, each with what it means, and the count every type has.
fn measures(engine: &Engine<'_>, actor: &Actor, ty: &str) -> Vec<(String, String)> {
    let Some(t) = engine.compiled.ontology.object_types.get(ty) else { return Vec::new() };
    let mut out: Vec<(String, String)> = t.functions.iter().filter(|(name, f)| f.over == "set" && may(engine, actor, ty, name)).map(|(name, f)| (name.clone(), f.meaning.clone())).collect();
    out.push(("count".to_string(), format!("How many {ty} records there are.")));
    out
}

fn find_definition(engine: &Engine<'_>, actor: &Actor, ty: &str) -> Value {
    let meaning = &engine.compiled.ontology.object_types[ty].meaning;
    let mut properties = Map::new();
    for filter in filters(engine, actor, ty) {
        properties.insert(filter.param.clone(), filter_schema(&filter));
    }
    let named = values_named(engine, actor, ty);
    properties.insert("sort".to_string(), json!({ "type": "string", "enum": named, "description": "What to sort by, lowest first." }));
    properties.insert("descending".to_string(), json!({ "type": "boolean", "description": "Highest first." }));
    properties.insert("fields".to_string(), json!({ "type": "array", "items": { "type": "string", "enum": named }, "description": "Which values to give for each record. Its key values when left out." }));
    properties.insert("limit".to_string(), json!({ "type": "integer", "description": "At most 200. Defaults to 50." }));
    properties.insert("offset".to_string(), json!({ "type": "integer" }));
    json!({
        "name": format!("find_{ty}"),
        "description": format!("Finds {ty} records. {meaning} Every filter you give has to hold, and `total` says how many match. A record you can't read doesn't come back, and a value you can't read comes back as {{\"withheld\": true}}."),
        "inputSchema": { "type": "object", "properties": properties },
    })
}

fn measure_definition(engine: &Engine<'_>, actor: &Actor, ty: &str) -> Value {
    let measures = measures(engine, actor, ty);
    let listed: Vec<String> = measures.iter().map(|(name, meaning)| format!("`{name}`: {meaning}")).collect();
    let mut properties = Map::new();
    properties.insert("name".to_string(), json!({ "type": "string", "enum": measures.iter().map(|(n, _)| n).collect::<Vec<_>>() }));
    properties.insert("group_by".to_string(), json!({ "type": "string", "enum": groups(engine, actor, ty), "description": "One number for each of these, highest first, at most 100 of them. Leave it out for one total." }));
    for filter in filters(engine, actor, ty) {
        properties.insert(filter.param.clone(), filter_schema(&filter));
    }
    json!({
        "name": format!("measure_{ty}"),
        "description": format!("Works out one of the measures of {ty} records, over those that match every filter you give. {} It only counts records you may read, so say so when you report it.", listed.join(" ")),
        "inputSchema": { "type": "object", "properties": properties, "required": ["name"] },
    })
}

/// How many people approve an action at this many eyes.
fn approvals(eyes: i64) -> String {
    match eyes / 2 {
        0 => "you may run it alone".to_string(),
        1 => "a person approves it first".to_string(),
        n => format!("{n} people approve it first"),
    }
}

/// What approval an action needs, in words, naming a condition only if the actor may read all it reads.
pub(crate) fn approval_in_words(engine: &Engine<'_>, actor: &Actor, ty: &str, action: &str) -> String {
    let level = actor.clearance.level;
    let Some(cases) = tools::eyes_cases(&engine.compiled.ontology, ty, action, level) else {
        return format!("{}.", capitalised(&approvals(tools::eyes_at_level(&engine.compiled.ontology, ty, action, level))));
    };
    let mut said = Vec::new();
    for case in cases.as_array().into_iter().flatten() {
        let eyes = case["eyes"].as_i64().unwrap_or(4);
        match case["when"].as_str() {
            Some(when) => {
                let readable = engine.check(ty, when).is_ok_and(|checked| engine.covers(actor, ty, &checked.reads));
                if readable {
                    said.push(format!("when {when}, {}", approvals(eyes)));
                } else {
                    said.push(format!("in some cases, which depend on values you can't read, {}", approvals(eyes)));
                }
            }
            None => said.push(format!("otherwise {}", approvals(eyes))),
        }
    }
    format!("{}.", capitalised(&said.join("; ")))
}

fn capitalised(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map(|c| c.to_uppercase().collect::<String>() + chars.as_str()).unwrap_or_default()
}

/// A parameter of an action, as a tool's input takes it.
fn param_schema(engine: &Engine<'_>, p: &sepia_ontology::model::Param) -> Value {
    let mut schema = match p.ty.as_str() {
        "integer" => json!({ "type": "integer" }),
        "decimal" | "number" => json!({ "type": "number" }),
        "boolean" => json!({ "type": "boolean" }),
        "date" => json!({ "type": "string", "format": "date" }),
        "money" => json!({ "type": "object", "properties": { "amount": { "type": "number" }, "currency": { "type": "string" } }, "required": ["amount", "currency"] }),
        "enum" => json!({ "type": "string", "enum": p.values }),
        "list" => json!({ "type": "array" }),
        ty if engine.compiled.ontology.object_types.contains_key(ty) => json!({ "type": "string", "description": format!("A {ty}, written {ty}/id.") }),
        _ => json!({ "type": "string" }),
    };
    let form = schema.get("description").and_then(Value::as_str).map(str::to_string).unwrap_or_default();
    schema["description"] = json!(format!("{} {form}", p.meaning).trim().to_string());
    schema
}

fn action_definition(engine: &Engine<'_>, actor: &Actor, ty: &str, name: &str, surface: Surface) -> Value {
    let action = &engine.compiled.ontology.object_types[ty].actions[name];
    let mut params = Map::new();
    let mut needed = Vec::new();
    for (param, p) in &action.params {
        params.insert(param.clone(), param_schema(engine, p));
        if p.required {
            needed.push(param.clone());
        }
    }
    let creates = action.target == "none";
    let mut properties = Map::new();
    let mut required = Vec::new();
    if !creates {
        properties.insert("object".to_string(), json!({ "type": "string", "description": format!("The {ty}, written {ty}/id.") }));
        required.push("object");
    }
    properties.insert("params".to_string(), json!({ "type": "object", "properties": params, "required": needed }));
    properties.insert("reason".to_string(), json!({ "type": "string", "description": "Why, for the people who'll read it." }));
    // Where its inputs were read in a document, if they were, so a person can check each against its passage.
    if !action.params.is_empty() {
        properties.insert("quotes".to_string(), crate::acting::quotes_param());
    }
    // Over MCP the client says what makes a retry the same attempt. Sepia's own loop does that itself.
    if surface == Surface::Mcp {
        properties.insert("key".to_string(), json!({ "type": "string", "description": "Any text you choose for this attempt: asking again with the same key gives the same run, so a retry can't do it twice." }));
        required.push("key");
    }
    required.push("reason");
    let what = if creates { format!("Makes a new {ty}.") } else { format!("On one {ty}.") };
    let when = if action.use_when.is_empty() { String::new() } else { format!(" Use it when: {}", action.use_when) };
    json!({
        "name": format!("{ty}_{name}"),
        "description": format!("{} {what}{when} {} It comes back `done`, `waiting` for a person to approve it, or `pending` while it's sent to another system, with a run id to check with `proposal`. Its limits can't be argued with.", action.meaning, approval_in_words(engine, actor, ty, name)),
        "inputSchema": { "type": "object", "properties": properties, "required": required },
    })
}

/// A type's tool, as the general tool it stands for and that tool's arguments. A type the actor can't read, or an
/// action it can't run, is refused the same way as a tool that doesn't exist, so a name never says what's there.
pub fn resolve(engine: &Engine<'_>, actor: &Actor, tool: &str, args: &Value) -> Option<Result<(String, Value), Refusal>> {
    let grown = grown(engine, tool)?;
    let unknown = || Refusal::new("unknown_tool", format!("There's no tool `{tool}`."), "Use one of the tools listed.");
    let ty = grown.ty().to_string();
    if !engine.can_read_type(actor, &ty) {
        return Some(Err(unknown()));
    }
    Some(match grown {
        Grown::Find(_) => (|| {
            let named = values_named(engine, actor, &ty);
            let mut asked = json!({ "type": ty });
            if let Some(sort) = args.get("sort").filter(|s| !s.is_null()) {
                if !sort.as_str().is_some_and(|s| named.iter().any(|n| n == s)) {
                    return Err(Refusal::new("bad_sort", format!("`find_{ty}` can't sort by {sort}."), "Sort by one of the values its definition lists."));
                }
                asked["sort"] = sort.clone();
            }
            if let Some(fields) = args.get("fields").filter(|f| !f.is_null()) {
                let list = fields.as_array().filter(|l| l.iter().all(|f| f.as_str().is_some_and(|f| named.iter().any(|n| n == f))));
                if list.is_none() {
                    return Err(Refusal::new("bad_fields", format!("`fields` on `find_{ty}` is a list of the values its definition lists."), "Name only those values."));
                }
                asked["fields"] = fields.clone();
            }
            for copied in ["descending", "limit", "offset"] {
                if let Some(value) = args.get(copied).filter(|v| !v.is_null()) {
                    asked[copied] = value.clone();
                }
            }
            if let Some(filter) = filter_expression(engine, actor, &ty, tool, args, &["sort", "fields", "descending", "limit", "offset"])? {
                asked["filter"] = json!(filter);
            }
            Ok(("query".to_string(), asked))
        })(),
        Grown::Measure(_) => (|| {
            let name = args.get("name").and_then(Value::as_str).ok_or_else(|| Refusal::new("missing_argument", "`name` is required.", "Give the measure's name."))?;
            if !measures(engine, actor, &ty).iter().any(|(n, _)| n == name) {
                return Err(Refusal::new("unknown_measure", format!("{ty} has no measure `{name}` that you can read."), format!("Use one of the measures `measure_{ty}` lists.")));
            }
            let mut asked = json!({ "name": format!("{ty}.{name}") });
            if let Some(group) = args.get("group_by").filter(|g| !g.is_null()) {
                if !group.as_str().is_some_and(|g| groups(engine, actor, &ty).iter().any(|x| x == g)) {
                    return Err(Refusal::new("bad_group", format!("`measure_{ty}` can't group by {group}."), "Group by one of the values its definition lists."));
                }
                asked["group_by"] = group.clone();
            }
            if let Some(filter) = filter_expression(engine, actor, &ty, tool, args, &["name", "group_by"])? {
                asked["filter"] = json!(filter);
            }
            Ok(("metric".to_string(), asked))
        })(),
        Grown::Act(_, action) => {
            if reads_only(actor) || !actor.clearance.covers(&engine.run_need(&ty, &action)) {
                return Some(Err(unknown()));
            }
            let mut asked = args.as_object().cloned().unwrap_or_default();
            asked.insert("action".to_string(), json!(action));
            if engine.compiled.ontology.object_types[&ty].actions[&action].target == "none" {
                asked.remove("object");
                asked.insert("type".to_string(), json!(ty));
            } else if let Some(object) = asked.get("object").and_then(Value::as_str)
                && !object.starts_with(&format!("{ty}/"))
            {
                return Some(Err(Refusal::new("wrong_type", format!("`{tool}` is for a {ty}, not {object}."), format!("Give a {ty}, written {ty}/id."))));
            }
            Ok(("run_action".to_string(), Value::Object(asked)))
        }
    })
}
