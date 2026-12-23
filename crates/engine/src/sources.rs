//! Sources: each connector the worker has, connected from the browser, and each source's state, schedule
//! and history on one line.
//!
//! A source's login comes from `SEPIA_SOURCE_<SOURCE>_DSN` where Sepia runs, or is given in Build's Connect and kept
//! only sealed (`crate::logins`): never from a file, and never back out of the store, into an error or onto the record.
//! The variable wins when both are there. So connecting a source here means choosing its connector, giving what isn't
//! secret (its name, what to read, how often) and its login or the variable's name, and having Sepia check the source
//! answers. The check is the worker's (`sepia-worker check-source`), and it says what went wrong in Sepia's own words,
//! never the connector's, which can quote the login or what the source holds.
//!
//! Adding or changing a source is for whoever may manage and has Build on their rail, because what a source holds is
//! data nobody has classified yet, which counts as the highest level. Reading the sources' lines is the `sources` tool,
//! through the guard, for the same people.

use serde_json::{Map, Value, json};

/// One connector the worker has that reads a source's tables, as the browser offers it: its manifest in the registry
/// (`crate::connectors`). `mail` only sends and reads replies, and `webhook` only calls out, so each signs in for its
/// app instead.
pub type Reader = crate::connectors::Manifest;

/// The types a REST entity's field can have, as the rest connector reads them.
pub const FIELD_TYPES: [&str; 7] = ["string", "text", "integer", "decimal", "boolean", "date", "timestamp"];

/// The most entities, and fields in one, a profile written here may hold.
const MOST_ENTITIES: usize = 50;
const MOST_FIELDS: usize = 200;

pub fn reader(name: &str) -> Option<&'static Reader> {
    crate::connectors::readers().find(|r| r.name == name)
}

/// The catalog, as the screen shows it.
pub fn catalog() -> Value {
    json!(crate::connectors::readers().map(|r| json!({ "name": r.name, "reads": r.reads, "login": r.login, "needs_entities": r.needs_entities })).collect::<Vec<_>>())
}

/// The environment variable that holds a source's login.
pub fn dsn_env(name: &str) -> String {
    format!("SEPIA_SOURCE_{}_DSN", name.to_uppercase())
}

/// Whether a source's login is set where Sepia runs. Only whether, never what.
pub fn login_set(name: &str) -> bool {
    std::env::var_os(dsn_env(name)).is_some_and(|v| !v.is_empty())
}

/// A source's name, as the worker and the model take it.
pub fn is_a_plain_name(name: &str) -> bool {
    name.len() <= 40 && name.chars().next().is_some_and(|c| c.is_ascii_lowercase()) && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

/// What goes on the record of a step that's given sources: all of it but what to read, which a person writes by hand and
/// could paste anything into, and any login, which is never kept anywhere but sealed. Sepia writes the profile again from
/// what to read, and keeps that with the change.
pub fn on_record(body: &Value) -> Value {
    let mut out = body.clone();
    let mark = |v: &mut Value| {
        if let Some(o) = v.as_object_mut() {
            if o.contains_key("entities") {
                o.insert("entities".into(), json!("given, not kept here"));
            }
            if o.contains_key("login") {
                o.insert("login".into(), json!("given, sealed, not kept here"));
            }
        }
    };
    mark(&mut out);
    if let Some(sources) = out.get_mut("sources").and_then(Value::as_array_mut) {
        sources.iter_mut().for_each(mark);
    }
    out
}

/// A refusal, as the manager's API says it.
fn no(code: &str, message: impl Into<String>, fix: impl Into<String>) -> Value {
    json!({ "error": code, "message": message.into(), "fix": fix.into() })
}

/// A source someone wants to connect, from what the browser sent: checked, with the profile it's read with when its
/// connector needs one.
#[derive(Debug, Clone)]
pub struct Given {
    pub name: String,
    pub connector: String,
    /// The system's profile, `connectors/<name>.yaml`, for a connector that reads what it can do from one.
    pub profile: Option<String>,
    /// How often it syncs, in minutes, or `None` for only when asked. Absent: the model's schedule.
    pub schedule: Option<Option<i32>>,
    /// A ready kind of a connector's system, such as `opensanctions` for the files connector reading its export.
    pub preset: Option<String>,
    /// The tables to read, `schema.name` as the check listed them, when only some are. Absent: all of them.
    pub tables: Option<Vec<String>>,
}

/// The most tables a source may be told to read by name.
const MOST_TABLES: usize = 500;

/// A table's name as a check lists it, `schema.name`, in whatever letters its database has: `public.Aufträge`, or one
/// with spaces. It goes to the worker inside one argument, as JSON, is only read when the database's own catalog lists
/// it, and is always quoted there. A name with a line break or another control character isn't one.
fn table_name(name: &str) -> bool {
    !name.trim().is_empty() && name.chars().count() <= 300 && !name.chars().any(char::is_control)
}

/// Reads one source from a request: `name`, `connector`, `entities` for `rest`, and `every_minutes` or `manual`.
/// `level` is the lowest level of the model, which the profile of a source that's only read is given.
pub fn given(source: &Value, level: &str) -> Result<Given, Value> {
    let name = source["name"].as_str().unwrap_or_default().trim().to_string();
    let connector = source["connector"].as_str().unwrap_or_default().trim().to_string();
    if !is_a_plain_name(&name) {
        return Err(no("bad_source", "A source's name is lowercase letters, digits and underscores, starting with a letter.", "Choose a name such as erp or supplier_portal."));
    }
    let Some(reader) = reader(&connector) else {
        return Err(no("bad_connector", format!("There's no connector called {connector} that reads a source."), format!("Use one of: {}.", crate::connectors::reader_names().join(", "))));
    };
    let preset = match source["preset"].as_str() {
        None => None,
        Some(preset) if crate::connectors::is_preset(preset, &connector) => Some(preset.to_string()),
        Some(_) => return Err(no("bad_preset", "That isn't a kind of system this connector reads.", "Choose the system from Build's Connect.")),
    };
    let profile = if reader.needs_entities {
        let section = source["entities"].as_str().unwrap_or_default();
        Some(rest_profile(&name, section, level).map_err(|(message, fix)| no("bad_entities", message, fix))?)
    } else if preset.as_deref() == Some("opensanctions") {
        Some(opensanctions_profile(&name, level))
    } else {
        None
    };
    let tables = match &source["tables"] {
        Value::Null => None,
        Value::Array(list) => {
            let names: Vec<String> = list.iter().filter_map(Value::as_str).map(str::to_string).collect();
            if names.is_empty() || names.len() != list.len() || names.len() > MOST_TABLES || !names.iter().all(|t| table_name(t)) {
                return Err(no("bad_tables", "Those aren't tables Sepia can read by name.", "Tick at least one of the tables the check found."));
            }
            Some(names)
        }
        _ => return Err(no("bad_tables", "Say which tables to read as a list.", "Tick the tables the check found.")),
    };
    let schedule = if source["manual"] == true {
        Some(None)
    } else {
        match source["every_minutes"].as_i64() {
            Some(m) if crate::manager::SCHEDULES.contains(&(m as i32)) => Some(Some(m as i32)),
            Some(_) => return Err(no("bad_schedule", "That isn't a schedule a source can have.", format!("Sync every {} minutes, or only when asked.", crate::manager::SCHEDULES.map(|m| m.to_string()).join(", ")))),
            None => None,
        }
    };
    Ok(Given { name, connector, profile, schedule, preset, tables })
}

/// The profile of an OpenSanctions export read as a files source: its simplified `targets.simple.csv`, read with the
/// files connector's ready profile for it, so every column is text and `id` is the key. Its level is the model's
/// lowest, since the list is public.
pub fn opensanctions_profile(name: &str, level: &str) -> String {
    format!(
        "# {name}, an OpenSanctions export connected from the browser: its targets.simple.csv, in the folder given as its login.
# It's only read, so nothing is ever sent to it.
connector: {name}
type: files
security: {{ level: {level} }}
files:
  tables:
    sanctions.targets_simple:
      ready: opensanctions_targets_simple
      files: targets.simple.csv
"
    )
}

fn plain_field(name: &str) -> bool {
    name.len() <= 63 && name.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_') && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// A path on the system's own address: no other address, no way up, no query.
fn plain_path(path: &str) -> bool {
    path.starts_with('/') && path.len() <= 200 && !path.contains("..") && !path.contains("//") && path.chars().all(|c| c.is_ascii_alphanumeric() || "/_-.~".contains(c))
}

/// The profile of a REST system read as a source, from the `rest` section the person wrote: which entities to read, at
/// which path, with which key and fields. It's checked part by part and written out again by Sepia, so nothing but what
/// the rest connector reads goes in, and it has no operations: a write to the system is added in a change, and
/// reviewed. Its level is the model's lowest, so nothing above that could ever be sent to it.
pub fn rest_profile(name: &str, section: &str, level: &str) -> Result<String, (String, String)> {
    let example = "Write it as `entities:`, then each entity's name with its `path`, its `key` and its `fields`, each field with its type.";
    if section.trim().is_empty() {
        return Err(("Say which entities to read.".to_string(), example.to_string()));
    }
    let yaml: serde_norway::Value = serde_norway::from_str(section).map_err(|_| ("The entities aren't YAML Sepia can read.".to_string(), example.to_string()))?;
    let written: Value = serde_json::to_value(&yaml).map_err(|_| ("The entities aren't YAML Sepia can read.".to_string(), example.to_string()))?;
    let Some(top) = written.as_object() else { return Err(("The entities have to be a mapping.".to_string(), example.to_string())) };
    if let Some(other) = top.keys().find(|k| *k != "entities" && *k != "base_path") {
        return Err((format!("`{other}` isn't something the rest connector reads."), "Keep to `entities`, and `base_path` if every path starts the same way.".to_string()));
    }
    let mut rest = Map::new();
    if let Some(base) = top.get("base_path") {
        match base.as_str() {
            Some(base) if plain_path(base) => {
                rest.insert("base_path".into(), json!(base));
            }
            _ => return Err(("`base_path` has to be a path on the system's own address, such as /v1.".to_string(), "Start it with /, and use letters, digits, - and _.".to_string())),
        }
    }
    let Some(entities) = top.get("entities").and_then(Value::as_object).filter(|e| !e.is_empty()) else {
        return Err(("Say which entities to read, under `entities:`.".to_string(), example.to_string()));
    };
    if entities.len() > MOST_ENTITIES {
        return Err((format!("That's more than {MOST_ENTITIES} entities."), "Connect the ones the model needs, and add more in a later change.".to_string()));
    }
    let mut out = Map::new();
    for (entity, spec) in entities {
        if !is_a_plain_name(entity) {
            return Err((format!("`{entity}` isn't a plain name for an entity."), "Use lowercase letters, digits and underscores, starting with a letter.".to_string()));
        }
        let Some(spec) = spec.as_object() else { return Err((format!("`{entity}` needs its `path`, `key` and `fields`."), example.to_string())) };
        if let Some(other) = spec.keys().find(|k| !["path", "key", "fields"].contains(&k.as_str())) {
            return Err((format!("`{entity}.{other}` isn't something the rest connector reads."), "Give each entity only its `path`, `key` and `fields`.".to_string()));
        }
        let path = spec.get("path").and_then(Value::as_str).unwrap_or_default();
        if !plain_path(path) {
            return Err((format!("`{entity}` needs a `path` on the system's own address, such as /messages."), "Start it with /, and use letters, digits, - and _.".to_string()));
        }
        let Some(fields) = spec.get("fields").and_then(Value::as_object).filter(|f| !f.is_empty()) else {
            return Err((format!("`{entity}` needs its `fields`, each with its type."), format!("Give each field one of: {}.", FIELD_TYPES.join(", "))));
        };
        if fields.len() > MOST_FIELDS {
            return Err((format!("`{entity}` has more than {MOST_FIELDS} fields."), "Read the fields the model needs.".to_string()));
        }
        let mut kept = Map::new();
        for (field, ty) in fields {
            if !plain_field(field) {
                return Err((format!("`{entity}.{field}` isn't a plain name for a field."), "Use letters, digits and underscores, as the API names it.".to_string()));
            }
            match ty.as_str() {
                Some(ty) if FIELD_TYPES.contains(&ty) => {
                    kept.insert(field.clone(), json!(ty));
                }
                _ => return Err((format!("`{entity}.{field}` has a type the rest connector doesn't read."), format!("Use one of: {}.", FIELD_TYPES.join(", ")))),
            }
        }
        let key = spec.get("key").and_then(Value::as_str).unwrap_or("id");
        if !kept.contains_key(key) {
            return Err((format!("`{entity}`'s key, `{key}`, isn't one of its fields."), "Name the field that tells its records apart, and list it under `fields`.".to_string()));
        }
        out.insert(entity.clone(), json!({ "path": path, "key": key, "fields": kept }));
    }
    rest.insert("entities".into(), Value::Object(out));
    let profile = json!({ "connector": name, "type": "rest", "security": { "level": level }, "rest": rest });
    let body = serde_norway::to_string(&profile).map_err(|_| ("The profile couldn't be written.".to_string(), "Try again.".to_string()))?;
    Ok(format!(
        "# {name}, connected from the browser. Its login is {} in Sepia's environment or sealed in Sepia, never this file.\n# It's only read. A write to it is an operation added here in a change, and reviewed.\n{body}",
        dsn_env(name)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    const MESSAGES: &str = "entities:\n  messages:\n    path: /messages\n    key: id\n    fields: { id: string, received_at: timestamp, text: text }\n";

    #[test]
    fn a_rest_profile_is_written_again_by_sepia_with_no_operations() {
        let profile = rest_profile("supplier", MESSAGES, "public").unwrap();
        assert!(profile.contains("connector: supplier") && profile.contains("type: rest") && profile.contains("level: public"), "{profile}");
        assert!(profile.contains("path: /messages") && profile.contains("received_at: timestamp"), "{profile}");
        assert!(!profile.contains("operations"), "{profile}");
        // It compiles as a profile.
        let compiled = sepia_ontology::compile_full(&sepia_ontology::Inputs {
            ontology: "language: \"0.1\"\nlevels: [public, internal]\nobject_types: {}\n".to_string(),
            bindings: None,
            connectors: vec![("supplier".to_string(), profile)],
        });
        assert!(compiled.is_ok(), "{:?}", compiled.err().map(|o| o.errors));
    }

    #[test]
    fn a_rest_profile_takes_only_what_the_connector_reads() {
        let wrong = [
            ("entities:\n  m:\n    path: https://elsewhere.example/x\n    fields: { id: string }\n", "path"),
            ("entities:\n  m:\n    path: /../admin\n    fields: { id: string }\n", "path"),
            ("entities:\n  m:\n    path: /m\n    fields: { id: blob }\n", "type"),
            ("entities:\n  m:\n    path: /m\n    key: ref\n    fields: { id: string }\n", "key"),
            ("entities:\n  m:\n    path: /m\n    fields: { id: string }\n    headers: { Authorization: x }\n", "headers"),
            ("operations:\n  wipe: {}\n", "operations"),
            ("entities: [1, 2]\n", "entities"),
            ("{{{", "YAML"),
        ];
        for (section, said) in wrong {
            let (message, fix) = rest_profile("s", section, "public").unwrap_err();
            assert!(message.contains(said) || fix.contains(said), "{section}: {message} {fix}");
        }
    }
}
