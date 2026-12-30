//! What a client is offered as resources beyond one record's address: what's waiting for it, a template for each type
//! it may read, and the parts of records it has read, which an action it runs names as its evidence.
//!
//! Everything here is read through `Engine::call` at the client's clearance, through `resources`, so a listing names
//! nothing above it and is on the record like any other read.

use super::SCHEME;
use sepia_engine::engine::Engine;
use sepia_engine::tools;
use serde_json::{Map, Value, json};

/// How many open signals one page of the listing names. The rest follow with its cursor.
const SIGNALS_PER_PAGE: i64 = 100;

/// How many pieces of the client's own work the listing names. `work` lists them all.
const WORK_LISTED: i64 = 50;

/// How many records an action's evidence names, the ones read last. A long connection reads far more than one
/// decision rests on.
const RECORDS_CITED: usize = 20;

/// A call as whoever holds this token now, marked as made through `through`. An account that can't be used is refused
/// and logged the same way as any other call it makes.
pub(super) fn call(engine: &mut Engine<'_>, token: &str, through: &str, tool: &str, args: &Value) -> Value {
    match engine.authenticate(token) {
        Ok(actor) => engine.call_through(&actor, through, tool, args),
        Err(_) => engine.call_with_token(token, tool, args),
    }
}

/// A refusal in the words the call gave it, which never say whether something hidden exists.
pub(super) fn refused(result: &Value) -> String {
    format!("{} {}", result["message"].as_str().unwrap_or_default(), result["fix"].as_str().unwrap_or_default()).trim().to_string()
}

/// One page of what's waiting for the client: on the first page, the records its open work is on, then every page
/// names open signals it may read, most severe first, each as `sepia://Signal/id`.
pub(super) fn list(engine: &mut Engine<'_>, token: &str, cursor: Option<&str>) -> Result<Value, (i64, String)> {
    let offset = match cursor {
        None => 0,
        Some(cursor) => cursor.parse::<i64>().ok().filter(|n| *n >= 0).ok_or((-32602, "That cursor isn't one this server gave. List again without it.".to_string()))?,
    };
    let mut resources = Vec::new();
    if offset == 0 {
        let work = call(engine, token, "resources", "work", &json!({ "owner": "me", "limit": WORK_LISTED }));
        if work.get("error").is_some() {
            return Err((-32603, refused(&work)));
        }
        let mut seen: Vec<&str> = Vec::new();
        for item in work["work"].as_array().into_iter().flatten() {
            let Some(object) = item["object"].as_str() else { continue };
            if seen.contains(&object) {
                continue;
            }
            seen.push(object);
            // A title a person wrote is their words, so it isn't passed on as the resource's own.
            let about = if item["origin"] == "rule" { format!("Work waiting on it: {}.", item["title"].as_str().unwrap_or_default()) } else { "Work waiting on it.".to_string() };
            resources.push(resource(object, &item["record"], &about, None));
        }
    }
    let signals = call(engine, token, "resources", "flags", &json!({ "limit": SIGNALS_PER_PAGE, "offset": offset }));
    if signals.get("error").is_some() {
        return Err((-32603, refused(&signals)));
    }
    for flag in signals["flags"].as_array().into_iter().flatten() {
        let (Some(id), Some(object)) = (flag["id"].as_i64(), flag["object"].as_str()) else { continue };
        let what = flag["rule"].as_str().map(str::to_string).unwrap_or_else(|| format!("{} signal", flag["kind"].as_str().unwrap_or("a")));
        let title = match flag["title"].as_str() {
            Some(title) => format!("{what} on {title}"),
            None => format!("{what} on {object}"),
        };
        let meaning = flag["meaning"].as_str().map(|m| format!(" {m}")).unwrap_or_default();
        let about = format!("A {} signal on {object}.{meaning} Decide it with the decide_signal prompt.", flag["severity"].as_str().unwrap_or("low"));
        let priority = match flag["severity"].as_str() {
            Some("high") => 1.0,
            Some("medium") => 0.6,
            _ => 0.3,
        };
        resources.push(resource(&format!("Signal/{id}"), &json!(title), &about, Some(priority)));
    }
    let mut out = json!({ "resources": resources });
    let total = signals["total"].as_i64().unwrap_or(0);
    if offset + SIGNALS_PER_PAGE < total {
        out["nextCursor"] = json!((offset + SIGNALS_PER_PAGE).to_string());
    }
    Ok(out)
}

fn resource(object: &str, title: &Value, about: &str, priority: Option<f64>) -> Value {
    let mut out = json!({ "uri": format!("{SCHEME}{object}"), "name": object, "description": about, "mimeType": "application/json" });
    if let Some(title) = title.as_str() {
        out["title"] = json!(title);
    }
    if let Some(priority) = priority {
        out["annotations"] = json!({ "audience": ["assistant"], "priority": priority });
    }
    out
}

/// The address of any record, then one for each type the client may read, Sepia's own included, from its orientation.
pub(super) fn templates(engine: &mut Engine<'_>, token: &str) -> Value {
    let mut templates = vec![json!({
        "uriTemplate": "sepia://{type}/{id}",
        "name": "record",
        "title": "A record",
        "description": "One record as its semantic object: identity, values with their sources, links, measures, signals, history and the actions you may run, at your clearance. Use the address `search` or `query` returned, as in sepia://Invoice/erp:500684.",
        "mimeType": "application/json",
    })];
    let oriented = call(engine, token, "resources", "orient", &json!({}));
    let types = oriented["map"]["types"].as_array().into_iter().flatten().chain(oriented["map"]["sepias_own_types"].as_array().into_iter().flatten());
    for t in types {
        let Some(name) = t["type"].as_str() else { continue };
        templates.push(json!({
            "uriTemplate": format!("{SCHEME}{name}/{{id}}"),
            "name": name,
            "title": name,
            "description": t["meaning"].as_str().unwrap_or_default(),
            "mimeType": "application/json",
        }));
    }
    json!({ "resourceTemplates": templates })
}

/// The parts of records a connection has read, as `read` gave them, oldest first.
#[derive(Clone, Default)]
pub(super) struct Reads {
    records: Vec<(String, Vec<String>, Option<String>)>,
    /// For each of Sepia's own records read, such as a signal or a decision, the records its links name: what it's about.
    about: Vec<(String, Vec<String>)>,
}

impl Reads {
    /// Keeps the parts a successful read gave, and when it was made.
    pub(super) fn note(&mut self, engine: &mut Engine<'_>, read: &Value) {
        let Some(object) = read["object"].as_str().filter(|_| read.get("error").is_none()) else { return };
        let mut parts: Vec<String> = tools::PARTS.iter().filter_map(|p| read[p]["part"].as_str().map(str::to_string)).collect();
        if let Some(at) = self.records.iter().position(|(o, _, _)| o == object) {
            let (_, before, _) = self.records.remove(at);
            for part in before {
                if !parts.contains(&part) {
                    parts.push(part);
                }
            }
        }
        let at = engine.client.query_one("SELECT clock_timestamp()::text", &[]).ok().and_then(|row| row.try_get::<_, String>(0).ok());
        self.records.push((object.to_string(), parts, at));
        if self.records.len() > RECORDS_CITED {
            self.records.remove(0);
        }
        if object.split_once('/').is_some_and(|(ty, _)| tools::own::is_own_type(ty)) {
            let named: Vec<String> = read["links"]["links"]
                .as_array()
                .into_iter()
                .flatten()
                .flat_map(|l| l["first"].as_array().into_iter().flatten())
                .filter_map(|t| t["object"].as_str().map(str::to_string))
                .collect();
            self.about.retain(|(o, _)| o != object);
            self.about.push((object.to_string(), named));
            if self.about.len() > RECORDS_CITED {
                self.about.remove(0);
            }
        }
    }

    /// Adds what another call on the same connection read, each record at the time it was read last.
    pub(super) fn add(&mut self, other: Reads) {
        for (object, mut parts, mut at) in other.records {
            if let Some(i) = self.records.iter().position(|(o, _, _)| *o == object) {
                let (_, ours, our_at) = self.records.remove(i);
                parts.extend(ours.into_iter().filter(|p| !parts.contains(p)).collect::<Vec<_>>());
                at = at.max(our_at);
            }
            self.records.push((object, parts, at));
        }
        self.records.sort_by(|(_, _, a), (_, _, b)| a.cmp(b));
        self.records.drain(..self.records.len().saturating_sub(RECORDS_CITED));
        for (object, named) in other.about {
            self.about.retain(|(o, _)| *o != object);
            self.about.push((object, named));
        }
        self.about.drain(..self.about.len().saturating_sub(RECORDS_CITED));
    }

    /// What an action on `object` names as its evidence: the parts of that record read, and of Sepia's own records about
    /// it, such as the signal raised on it, and when each was read, so a person opens it as it stood then. An action that
    /// names no record, such as one that creates a record, names every record read. Sepia read these itself, so they
    /// count as evidence, unlike what a client says it read.
    pub(super) fn evidence(&self, object: Option<&str>) -> Option<Value> {
        let cited = |o: &String| match object {
            None => true,
            Some(object) => o == object || self.about.iter().any(|(own, named)| own == o && named.iter().any(|n| n == object)),
        };
        let records: Vec<&(String, Vec<String>, Option<String>)> = self.records.iter().filter(|(o, _, _)| cited(o)).collect();
        if records.is_empty() {
            return None;
        }
        let parts: Vec<&String> = records.iter().flat_map(|(_, parts, _)| parts).collect();
        let at: Map<String, Value> = records.iter().filter_map(|(o, _, at)| at.as_ref().map(|at| (o.clone(), json!(at)))).collect();
        Some(json!({ "parts_read": parts, "read_at": at }))
    }
}
