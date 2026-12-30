//! An app's manifest: the pack's files read into a [`Pack`], and what its app.yaml may say, checked whatever model it
//! goes into. A pack a workspace or an AI wrote is also held to the three gates of [`custom_problems`].

use super::{get, is_a_plain_name, is_a_type_name, strings, yaml_string};
use serde_json::{Value, json};
use serde_norway::{Mapping, Value as Yaml};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// The kinds of view an entry can be.
/// `backups` is Backups' own place: what's backed up, where it went and its restore checks, from Sepia's own
/// state rather than a type's records, for whoever may manage sources.
const VIEWS: [&str; 7] = ["table", "thread", "files", "board", "overview", "calendar", "backups"];
/// What app.yaml said about an app's meaning before language `0.2`, which a `0.2` pack says in its ontology.yaml.
pub const MEANING_KEYS: [&str; 5] = ["needs_source", "optional_source", "documents", "public", "undo_windows"];
/// The kinds of source an old app.yaml's `needs_source` named, as the capabilities that say them now. Any other kind,
/// such as `crm`, is a capability of that name, which a `0.2` pack declares itself.
const OLD_SOURCE_KINDS: [(&str, &str); 2] = [("files", "blob_store"), ("mail", "mailbox")];
/// What a pack's ontology.yaml may say at its top: its types, and since `0.2` the capabilities it needs.
const PACK_TOP_KEYS: [&str; 5] = ["language", "object_types", "needs_capability", "optional_capability", "capabilities"];
/// What app.yaml may say at its top.
const APP_KEYS: [&str; 15] = ["name", "icon", "version", "summary", "needs", "needs_source", "optional_source", "joins", "entries", "agents", "documents", "exports", "public", "undo_windows", "inline_parts"];
/// What an entry may say.
const ENTRY_KEYS: [&str; 23] = [
    "name", "label", "view", "type", "of", "columns", "filters", "sort", "actions", "group_by", "move_action", "period", "quick_actions", "widgets", "date", "late", "open", "hours",
    "quick_edit", "queue_mode", "since", "owner", "sum",
];
/// What a table's `queue_mode` may say: the label of the button that starts it, the property to call, and the action
/// that logs a call.
const QUEUE_KEYS: [&str; 3] = ["label", "call", "log"];
/// The kinds of widget an overview may have: a dashboard's, but for a graph, which is about one record.
const WIDGET_KINDS: [&str; 8] = ["number", "bars", "line", "table", "records", "flags", "decisions", "heading"];
/// The kinds of widget that read one of the model's measures.
pub const MEASURED: [&str; 4] = ["number", "bars", "line", "table"];
/// What a widget may say.
const WIDGET_KEYS: [&str; 14] = ["kind", "label", "width", "measure", "compare", "filter", "by", "dated_by", "type", "columns", "sort", "descending", "limit", "rule"];
/// How wide a widget can be, in twelfths of the tab, as a board's widgets are.
const WIDGET_WIDTHS: [i64; 4] = [3, 4, 6, 12];
/// The periods an overview can be read over.
pub const PERIODS: [&str; 3] = ["6m", "12m", "24m"];
/// How many records or flags a widget may list.
pub const MOST_LISTED: i64 = 20;
/// What a suggested agent may say.
const AGENT_KEYS: [&str; 4] = ["id", "task", "level", "handles"];

/// A pack as it's kept: its folder's name, its types, its app.yaml, and for a pack a system fills, its sources,
/// bindings and the profiles of the systems it reads.
#[derive(Clone, Debug)]
pub struct Pack {
    pub id: String,
    /// The language its ontology.yaml is written in, `0.1` or `0.2`.
    pub language: String,
    pub types: Mapping,
    /// What its ontology.yaml says at its top beside its types: the capabilities it needs, may use and declares (`0.2`).
    pub top: Mapping,
    pub app: Yaml,
    /// Its `bindings.yaml`, holding `sources` and `bindings`, if a system fills any of its types.
    pub bindings: Option<Yaml>,
    /// Each system's profile, from `connectors/<system>.yaml`, by the system's name.
    pub connectors: Vec<(String, String)>,
    /// The templates its documents and exports are rendered from, from `templates/`, by file name.
    pub templates: Vec<(String, String)>,
    /// Its `transforms.yaml`, if it stages a source's tables before its bindings read them.
    pub transforms: Option<String>,
    /// Its files, by path, as a folder holds them and `sepia.packs` keeps them.
    pub files: BTreeMap<String, String>,
}

impl Pack {
    /// Whether its ontology.yaml is written in language `0.2`, so it says what it means there.
    pub fn is_0_2(&self) -> bool {
        self.language == "0.2"
    }

    /// The capabilities it needs and may use: what its ontology.yaml asks for, or for a `0.1` pack what its app.yaml's
    /// `needs_source` and `optional_source` named, as the capabilities that say them now.
    pub fn capabilities(&self) -> (Vec<String>, Vec<String>) {
        let asked = |key: &str| match self.top.get(key) {
            Some(Yaml::String(one)) => vec![one.clone()],
            other => strings(other),
        };
        let old = |key: &str| get(&self.app, key).and_then(Yaml::as_str).map(|kind| OLD_SOURCE_KINDS.iter().find(|(k, _)| *k == kind).map(|(_, c)| c.to_string()).unwrap_or_else(|| kind.to_string())).into_iter().collect::<Vec<_>>();
        let (mut needs, mut optional) = (asked("needs_capability"), asked("optional_capability"));
        needs.extend(old("needs_source"));
        optional.extend(old("optional_source"));
        (needs, optional)
    }

    /// Each operation of each system its profiles describe, as `system.operation`.
    pub fn operations(&self) -> Vec<String> {
        operations_in(&self.connectors)
    }
}

/// Each operation of each profile, as `system.operation`.
fn operations_in(profiles: &[(String, String)]) -> Vec<String> {
    let mut out = Vec::new();
    for (system, text) in profiles {
        let profile: Yaml = serde_norway::from_str(text).unwrap_or(Yaml::Null);
        for (op, _) in get(&profile, "operations").and_then(Yaml::as_mapping).into_iter().flatten() {
            if let Some(op) = op.as_str() {
                out.push(format!("{system}.{op}"));
            }
        }
    }
    out
}

/// An operation's own text in a profile, so a change to it can be told from one left as it was.
fn operation_text(profiles: &[(String, String)], operation: &str) -> Option<String> {
    let (system, op) = operation.split_once('.')?;
    let (_, text) = profiles.iter().find(|(s, _)| s == system)?;
    let profile: Yaml = serde_norway::from_str(text).ok()?;
    serde_norway::to_string(get(&profile, "operations").and_then(|o| get(o, op))?).ok()
}

/// The operations a pack's profiles bring that the model's don't have, or have otherwise: each is a write to another
/// system nobody has looked at yet, so a pack a workspace or an AI wrote runs it only once a person has reviewed it.
pub fn new_operations(pack: &Pack, live_connectors: &[(String, String)]) -> Vec<String> {
    pack.operations().into_iter().filter(|op| operation_text(live_connectors, op).is_none_or(|theirs| Some(theirs) != operation_text(&pack.connectors, op))).collect()
}

/// The operations people reviewed, as `sepia.packs` keeps them, that are the same in the pack's new profiles, and so is
/// everything else their profile says. A review is of an operation as it was, so any other is asked for again.
pub fn still_reviewed(reviewed: &serde_json::Value, before: &[(String, String)], after: &[(String, String)]) -> serde_json::Value {
    let around = |profiles: &[(String, String)], operation: &str| -> Option<Yaml> {
        let (system, _) = operation.split_once('.')?;
        let (_, text) = profiles.iter().find(|(s, _)| s == system)?;
        let mut profile: Yaml = serde_norway::from_str(text).ok()?;
        profile.as_mapping_mut()?.remove("operations");
        Some(profile)
    };
    let same = |op: &str| operation_text(before, op).is_some_and(|was| operation_text(after, op).as_ref() == Some(&was)) && around(before, op) == around(after, op);
    serde_json::Value::Object(reviewed.as_object().into_iter().flatten().filter(|(op, _)| same(op)).map(|(op, by)| (op.clone(), by.clone())).collect())
}

/// The most files a pack may hold, and the most it may weigh in all.
pub const MOST_FILES: usize = 64;
const LARGEST_PACK: usize = 4 * 1024 * 1024;

/// Reads a pack from its folder: `ontology.yaml`, holding its types (and `language`, and in `0.2` the capabilities it
/// needs), and `app.yaml`, with `bindings.yaml`, `transforms.yaml`, the profiles in `connectors/` and the templates in
/// `templates/` if it has them. It's read into its files, as `sepia.packs` keeps a pack, and from those as any pack is.
pub fn read_pack(dir: &Path) -> Result<Pack, String> {
    let id = dir.file_name().and_then(|n| n.to_str()).filter(|n| is_a_plain_name(n)).ok_or_else(|| format!("{} isn't named as an app is: lower-case letters, digits and underscores.", dir.display()))?.to_string();
    let mut files = BTreeMap::new();
    for file in ["ontology.yaml", "app.yaml", "bindings.yaml", crate::transforms::FILE] {
        match std::fs::read_to_string(dir.join(file)) {
            Ok(text) => {
                files.insert(file.to_string(), text);
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && !["ontology.yaml", "app.yaml"].contains(&file) => {}
            Err(e) => return Err(format!("The app `{id}` has no {file} that can be read ({e}). A pack is a folder with ontology.yaml and app.yaml.")),
        }
    }
    let mut found: Vec<_> = std::fs::read_dir(dir.join("connectors")).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "yaml")).collect();
    found.sort();
    for file in found {
        let name = file.file_name().and_then(|s| s.to_str()).unwrap_or_default().to_string();
        let text = std::fs::read_to_string(&file).map_err(|e| format!("The app `{id}`'s profile {name} can't be read ({e})."))?;
        files.insert(format!("connectors/{name}"), text);
    }
    let mut found: Vec<_> = std::fs::read_dir(dir.join("templates")).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_file()).collect();
    found.sort();
    for file in found {
        let name = file.file_name().and_then(|n| n.to_str()).unwrap_or_default().to_string();
        let text = std::fs::read_to_string(&file).map_err(|e| format!("The template {} can't be read as text ({e}). Save it as UTF-8.", file.display()))?;
        files.insert(format!("templates/{name}"), text);
    }
    pack_from_files(&id, &files)
}

/// A pack from its files, by path: what a folder holds, or what a workspace or an AI saved in Sepia. Built-in packs and
/// the workspace's are one format, read here, and checked by one checker. Says what's wrong with the first file that
/// isn't right, and how to fix it.
pub fn pack_from_files(id: &str, files: &BTreeMap<String, String>) -> Result<Pack, String> {
    if files.len() > MOST_FILES || files.values().map(String::len).sum::<usize>() > LARGEST_PACK {
        return Err(format!("The app `{id}` holds more than {MOST_FILES} files or 4 MB. Take out what it doesn't use: the firm's logo comes from Settings."));
    }
    let required = |file: &str| files.get(file).ok_or_else(|| format!("The app `{id}` has no {file}. A pack is a folder with ontology.yaml and app.yaml."));
    let mut pack = parse_pack(id, required("ontology.yaml")?, required("app.yaml")?, files.get("bindings.yaml").map(String::as_str))?;
    let mut templates = 0;
    for (path, text) in files {
        match path.split_once('/') {
            None if ["ontology.yaml", "app.yaml", "bindings.yaml"].contains(&path.as_str()) => {}
            None if path == crate::transforms::FILE => pack.transforms = Some(text.clone()).filter(|t| !t.trim().is_empty()),
            Some(("connectors", file)) => {
                let system = file.strip_suffix(".yaml").filter(|s| is_a_plain_name(s)).ok_or_else(|| format!("The app `{id}` has a profile, {path}, that isn't named for a system: lower-case letters, digits and underscores, then .yaml."))?;
                pack.connectors.push((system.to_string(), text.clone()));
            }
            Some(("templates", name)) => {
                if let Some(why) = crate::documents::template_problem(name, text) {
                    return Err(format!("The app `{id}` can't be read: {why}"));
                }
                templates += 1;
                pack.templates.push((name.to_string(), text.clone()));
            }
            _ => return Err(format!("The app `{id}` has `{path}`, which a pack doesn't hold. A pack holds ontology.yaml, app.yaml, bindings.yaml, transforms.yaml, connectors/<system>.yaml and templates/<file>: take `{path}` out.")),
        }
    }
    if templates > crate::documents::MOST_TEMPLATES {
        return Err(format!("The app `{id}` brings {templates} templates, and a pack may bring at most {}. Take out the ones it doesn't use.", crate::documents::MOST_TEMPLATES));
    }
    pack.files = files.clone();
    Ok(pack)
}

/// Reads a pack from its text: what a folder's `ontology.yaml`, `app.yaml` and `bindings.yaml` hold. Its other files,
/// its profiles, templates and transforms, are read beside it by [`pack_from_files`].
pub fn parse_pack(id: &str, ontology_yaml: &str, app_yaml: &str, bindings_yaml: Option<&str>) -> Result<Pack, String> {
    if !is_a_plain_name(id) {
        return Err(format!("`{id}` isn't a name an app can have. Name it in lower-case letters, digits and underscores, starting with a letter, such as `field_visits`."));
    }
    let types: Yaml = serde_norway::from_str(ontology_yaml).map_err(|e| format!("The app `{id}`'s ontology.yaml isn't YAML: {e}. Fix it where the message says."))?;
    let app: Yaml = serde_norway::from_str(app_yaml).map_err(|e| format!("The app `{id}`'s app.yaml isn't YAML: {e}. Fix it as the message says."))?;
    if let Some(extra) = types.as_mapping().into_iter().flatten().filter_map(|(k, _)| k.as_str()).find(|k| !PACK_TOP_KEYS.contains(k)) {
        return Err(format!("The app `{id}`'s ontology.yaml has `{extra}`. A pack adds types, and the capabilities they need: take `{extra}` out, and keep {}.", PACK_TOP_KEYS.join(", ")));
    }
    let language = get(&types, "language").and_then(Yaml::as_str).unwrap_or("0.1").to_string();
    let mut top = Mapping::new();
    for key in ["needs_capability", "optional_capability", "capabilities"] {
        if let Some(value) = get(&types, key) {
            if language != "0.2" {
                return Err(format!("The app `{id}`'s ontology.yaml says `{key}`, which came with language 0.2. Say `language: \"0.2\"` at its top."));
            }
            top.insert(yaml_string(key), value.clone());
        }
    }
    let types = get(&types, "object_types").and_then(Yaml::as_mapping).filter(|m| !m.is_empty()).cloned().ok_or_else(|| format!("The app `{id}`'s ontology.yaml has no types. Write them under `object_types`, as a model does."))?;
    let bindings = match bindings_yaml.filter(|b| !b.trim().is_empty()) {
        Some(text) => {
            let bound: Yaml = serde_norway::from_str(text).map_err(|e| format!("The app `{id}`'s bindings.yaml isn't YAML: {e}"))?;
            if let Some(extra) = bound.as_mapping().into_iter().flatten().filter_map(|(k, _)| k.as_str()).find(|k| !["language", "sources", "bindings"].contains(k)) {
                return Err(format!("The app `{id}`'s bindings.yaml has `{extra}`. A pack's bindings only add `sources` and `bindings`: take `{extra}` out."));
            }
            if get(&bound, "bindings").is_some_and(|b| !b.is_null() && !b.is_sequence()) {
                return Err(format!("The app `{id}`'s bindings.yaml has `bindings` that isn't a list, so nothing would fill its types. Write each as `- object_type: Type`, with where it reads `from` under it."));
            }
            for binding in get(&bound, "bindings").and_then(Yaml::as_sequence).into_iter().flatten() {
                let ty = get(binding, "object_type").and_then(Yaml::as_str).unwrap_or_default();
                if !types.contains_key(ty) {
                    return Err(format!("The app `{id}`'s bindings.yaml fills `{ty}`, which isn't one of its types. A pack only fills its own types."));
                }
            }
            Some(bound)
        }
        None => None,
    };
    let mut files = BTreeMap::from([("ontology.yaml".to_string(), ontology_yaml.to_string()), ("app.yaml".to_string(), app_yaml.to_string())]);
    if let Some(text) = bindings_yaml.filter(|b| !b.trim().is_empty()) {
        files.insert("bindings.yaml".to_string(), text.to_string());
    }
    Ok(Pack { id: id.to_string(), language, types, top, app, bindings, connectors: Vec::new(), templates: Vec::new(), transforms: None, files })
}

/// What a binding may hold that's SQL run against a source.
const SQL_KEYS: [&str; 3] = ["query", "where", "sql"];

fn sql_in(y: &Yaml, found: &mut Vec<(String, String)>) {
    match y {
        Yaml::Mapping(m) => {
            for (k, v) in m {
                if let (Some(k), Some(sql)) = (k.as_str().filter(|k| SQL_KEYS.contains(k)), v.as_str()) {
                    found.push((k.to_string(), sql.to_string()));
                }
                sql_in(v, found);
            }
        }
        Yaml::Sequence(items) => items.iter().for_each(|i| sql_in(i, found)),
        _ => {}
    }
}

/// Whether SQL names a database's own catalog, such as its users and their rights, rather than a table of the firm's.
fn reads_a_catalog(sql: &str) -> Option<String> {
    let lower = sql.to_ascii_lowercase();
    let words: Vec<&str> = lower.split(|c: char| !c.is_ascii_alphanumeric() && c != '_').filter(|w| !w.is_empty()).collect();
    let own = ["information_schema", "pg_catalog", "mysql", "sys", "sqlite_master", "current_user", "current_role", "session_user", "current_setting", "current_database", "current_schema"];
    let catalog = words.iter().find(|w| own.contains(*w) || w.starts_with("pg_") || w.starts_with("duckdb_"))?;
    Some(format!("`{catalog}` is the database's own, not a table of the firm's."))
}

/// What a system's profile may not say when a pack a workspace or an AI wrote brings it: where the system is, or how to
/// sign in to it. Where it is comes from its login, given where Sepia runs or sealed in Sepia, which also pins its host.
const HOST_KEYS: [&str; 9] = ["url", "base_url", "host", "hostname", "endpoint", "server", "domain", "port", "proxy"];
const SECRET_KEYS: [&str; 12] = ["token", "password", "secret", "api_key", "apikey", "key", "dsn", "authorization", "headers", "username", "client_secret", "private_key"];

fn profile_says(y: &Yaml, at: &str, found: &mut Vec<String>) {
    match y {
        Yaml::Mapping(m) => {
            for (k, v) in m {
                let k = k.as_str().unwrap_or_default();
                let here = if at.is_empty() { k.to_string() } else { format!("{at}.{k}") };
                // An operation's parameters and what it returns are names and types, never values.
                if (k == "params" || k == "returns") && at.starts_with("operations.") {
                    continue;
                }
                let lower = k.to_ascii_lowercase();
                if HOST_KEYS.contains(&lower.as_str()) || SECRET_KEYS.contains(&lower.as_str()) || lower.ends_with("_url") || lower.ends_with("_token") || lower.ends_with("_secret") || lower.ends_with("_password") {
                    found.push(here.clone());
                    continue;
                }
                profile_says(v, &here, found);
            }
        }
        Yaml::Sequence(items) => items.iter().for_each(|i| profile_says(i, at, found)),
        Yaml::String(text) if text.contains("://") || text.split(['.', ':']).filter(|p| !p.is_empty()).count() == 4 && text.split(['.', ':']).take(4).all(|p| p.parse::<u8>().is_ok()) => found.push(at.to_string()),
        _ => {}
    }
}

/// What's wrong with a system's profile that a pack a workspace or an AI wrote brings, each with its fix: it may say
/// what the system offers, never where it is or how to sign in to it.
fn profile_problems(system: &str, text: &str) -> Vec<String> {
    let profile: Yaml = match serde_norway::from_str(text) {
        Ok(profile) => profile,
        Err(e) => return vec![format!("The app's profile for `{system}` isn't YAML: {e}. Fix it where the message says.")],
    };
    let mut found = Vec::new();
    profile_says(&profile, "", &mut found);
    found
        .into_iter()
        .map(|at| format!("The app's profile for `{system}` says `{at}`, which is where the system is or how to sign in to it. A profile in an app says only what the system offers: take `{at}` out, and give the system's login in Build's Connect, where Sepia seals it and pins its host."))
        .collect()
}

/// What's wrong with a template a pack brings, beside its name and size: it may only fill in the record it's given, in
/// the worker's sandbox, so it can't load another file or reach into how a value is made.
fn template_problems(name: &str, text: &str) -> Vec<String> {
    let mut problems = Vec::new();
    let mut rest = text;
    while let Some(open) = rest.find(['{']) {
        let after = &rest[open..];
        let close = match after.get(..2) {
            Some("{{") => "}}",
            Some("{%") => "%}",
            _ => {
                rest = &after[1..];
                continue;
            }
        };
        let Some(end) = after.find(close) else { break };
        let tag = &after[2..end];
        let words: Vec<&str> = tag.split(|c: char| !c.is_ascii_alphanumeric() && c != '_').filter(|w| !w.is_empty()).collect();
        if tag.contains("__") {
            problems.push(format!("The template {name} reaches into `__`, which the worker's sandbox refuses. Name only the record's values, such as `{{{{ doc.number }}}}`."));
        } else if close == "%}" && words.first().is_some_and(|w| ["include", "import", "extends", "from"].contains(w)) {
            problems.push(format!("The template {name} says `{}`, which loads another file. A template fills in its record on its own: write what it shows in it.", words[0]));
        }
        rest = &after[end + 2..];
    }
    problems.dedup();
    problems
}

/// What a pack a workspace or an AI wrote may not do, each said with its fix. Empty when it may be saved and installed.
/// It's the same pack a built-in one is, read and checked the same way, behind three gates:
///
/// - **Profiles.** A system's profile it brings says what the system offers, never where it is or how to sign in: its
///   login comes from where Sepia runs or is sealed in Build's Connect, as any system's does. Each operation the model
///   doesn't have yet runs only once a person has reviewed it ([`new_operations`]).
/// - **Transforms and bindings.** Its `transforms.yaml` is checked as a model's is, and every piece of SQL its bindings
///   hold is one statement that reads no file and reaches no other system, as a step's is. What a step fills is checked
///   against the sources it reads once the pack is installed into the model (`transforms::below_floor`).
/// - **Templates.** They're filled in the worker's sandbox, can't load another file, and an e-invoice's XML is checked
///   against its schema, as a built-in pack's are.
///
/// Everything else it says goes through the model's compiler and the views' checks, as any change does.
pub fn custom_problems(pack: &Pack, live_bindings: &str) -> Vec<String> {
    let mut problems = Vec::new();
    for (system, text) in &pack.connectors {
        problems.extend(profile_problems(system, text));
    }
    for (name, text) in &pack.templates {
        problems.extend(template_problems(name, text));
    }
    let live: Yaml = serde_norway::from_str(live_bindings).unwrap_or(Yaml::Null);
    let mut sources: Vec<String> = get(&live, "sources").and_then(Yaml::as_mapping).into_iter().flatten().filter_map(|(k, _)| k.as_str()).map(str::to_string).collect();
    if let Some(bound) = &pack.bindings {
        for (name, source) in get(bound, "sources").and_then(Yaml::as_mapping).into_iter().flatten() {
            let name = name.as_str().unwrap_or_default();
            let connector = get(source, "connector").and_then(Yaml::as_str).unwrap_or_default();
            match get(&live, "sources").and_then(|s| get(s, name)) {
                Some(theirs) if get(theirs, "connector").and_then(Yaml::as_str) != Some(connector) => {
                    problems.push(format!("The app's bindings.yaml reads `{name}` with the {connector} connector, and the model reads `{name}` with another. Use the connector the model uses for it, as Build's Sources shows, or give the app's source another name."))
                }
                Some(_) => {}
                None => sources.push(name.to_string()),
            }
            for key in source.as_mapping().into_iter().flatten().filter_map(|(k, _)| k.as_str()).filter(|k| !["connector", "timezone", "security"].contains(k)) {
                problems.push(format!("The app's bindings.yaml gives the source `{name}` `{key}`. A source in an app names its connector, timezone and level only: its login, and where it is, are given in Build's Connect."));
            }
        }
        let mut found = Vec::new();
        sql_in(get(bound, "bindings").unwrap_or(&Yaml::Null), &mut found);
        for (key, sql) in found {
            // A `query` is a whole SELECT, and `where` and a column's `sql` are what goes in one.
            let whole = if key == "query" { sql } else { format!("SELECT {sql}") };
            if let Some(why) = crate::transforms::unsafe_sql(&whole).or_else(|| reads_a_catalog(&whole)) {
                problems.push(format!("The app's bindings.yaml has `{key}` that can't run: {why} SQL in an app reads its sources' tables only, as a transform does."));
            }
        }
    }
    if let Some(text) = &pack.transforms
        && let Err(found) = crate::transforms::parse(text, &sources)
    {
        for p in found {
            problems.push(format!("The app's transforms.yaml can't be read at `{}`: {} {}", p.path, p.message, p.fix));
        }
    }
    problems
}

/// What's wrong with a pack's app.yaml, whatever model it goes into: its shape, and in a `0.2` pack anything it says
/// about the app's meaning, which the language says now.
pub fn check_pack(pack: &Pack) -> Vec<String> {
    let mut problems = check_shape(&pack.app);
    if pack.is_0_2() {
        for key in MEANING_KEYS.iter().filter(|k| get(&pack.app, k).is_some()) {
            let instead = match *key {
                "needs_source" | "optional_source" => "`needs_capability` or `optional_capability` at the top of its ontology.yaml",
                "documents" => "`freeze`, `sequence`, `render` and `archive_to` on the action that finalizes",
                "public" => "`public` on the action the page runs",
                _ => "`delay_seconds` on the action",
            };
            problems.push(format!("The app's ontology.yaml is language 0.2, so its app.yaml lays out its screens only, and `{key}` says what it means. Say it with {instead}, and take `{key}` out of app.yaml."));
        }
    }
    problems
}

/// What's wrong with an app.yaml's shape, whatever model it goes into: each problem says what to fix.
pub fn check_shape(app: &Yaml) -> Vec<String> {
    let mut problems = Vec::new();
    let Some(top) = app.as_mapping() else {
        return vec!["app.yaml isn't a map. Give it a `name`, an `icon` and its `entries`.".to_string()];
    };
    for key in top.keys().filter_map(Yaml::as_str) {
        if !APP_KEYS.contains(&key) {
            problems.push(format!("app.yaml has `{key}`, which an app doesn't have. It may have {}.", APP_KEYS.join(", ")));
        }
    }
    if get(app, "name").and_then(Yaml::as_str).is_none_or(|n| n.trim().is_empty()) {
        problems.push("app.yaml has no `name`. Give the app the name people see.".to_string());
    }
    if get(app, "icon").and_then(Yaml::as_str).is_none_or(|n| !is_a_plain_name(n)) {
        problems.push("app.yaml's `icon` is missing or isn't one plain word. Give one, such as `handshake`.".to_string());
    }
    for key in ["needs_source", "optional_source"] {
        if let Some(kind) = get(app, key) {
            if kind.as_str().is_none_or(|k| !is_a_plain_name(k)) {
                problems.push(format!("app.yaml's `{key}` isn't one plain name. Name the kind of system the app reads, such as `files`, or since language 0.2 say `needs_capability` in its ontology.yaml."));
            }
        }
    }
    let entries = get(app, "entries").and_then(Yaml::as_sequence);
    if entries.is_none_or(|e| e.is_empty()) {
        problems.push("app.yaml has no `entries`. Give at least one: a view over one of its types, shown as a tab.".to_string());
    }
    let mut names = BTreeSet::new();
    for (i, entry) in entries.into_iter().flatten().enumerate() {
        let name = get(entry, "name").and_then(Yaml::as_str).unwrap_or_default();
        let called = if name.is_empty() { format!("entry {}", i + 1) } else { format!("the view `{name}`") };
        if !is_a_plain_name(name) {
            problems.push(format!("app.yaml's entry {} has no plain `name`. Name it in lower-case letters, such as `leads`.", i + 1));
        } else if !names.insert(name.to_string()) {
            problems.push(format!("app.yaml has two views called `{name}`. Give each its own name."));
        }
        for key in entry.as_mapping().into_iter().flatten().filter_map(|(k, _)| k.as_str()) {
            if !ENTRY_KEYS.contains(&key) {
                problems.push(format!("In app.yaml, {called} has `{key}`, which a view doesn't have. A view may have {}.", ENTRY_KEYS.join(", ")));
            }
        }
        let view = get(entry, "view").and_then(Yaml::as_str).unwrap_or_default();
        if !VIEWS.contains(&view) {
            problems.push(format!("In app.yaml, {called} is shown as `{view}`. Say `view: table`, `board`, `calendar`, `thread`, `files`, `overview` or `backups`."));
        } else if view == "files" {
            if strings(get(entry, "of")).is_empty() {
                problems.push(format!("In app.yaml, {called} lists files, but not whose. Give `of`: the types whose records' documents it lists."));
            }
        } else if view == "overview" {
            problems.extend(overview_shape(entry, &called));
        } else if view == "backups" {
        } else if get(entry, "type").and_then(Yaml::as_str).is_none() {
            problems.push(format!("In app.yaml, {called} has no `type`. Name the type whose records it lists."));
        } else if view == "board" && get(entry, "group_by").and_then(Yaml::as_str).is_none_or(|g| g.trim().is_empty()) {
            problems.push(format!("In app.yaml, {called} is a board, so it needs `group_by`: the enum property whose values form its columns."));
        } else if view == "calendar" && get(entry, "date").and_then(Yaml::as_str).is_none_or(|d| d.trim().is_empty()) {
            problems.push(format!("In app.yaml, {called} is a calendar, so it needs `date`: the date that places each record on a day."));
        }
        for key in ["of", "columns", "filters", "actions", "quick_actions"] {
            problems.extend(names_shape(entry, key, &called));
        }
        problems.extend(sort_shape(entry, &called));
        problems.extend(worked_shape(entry, view, &called));
    }
    problems.extend(crate::documents::check_shape(app));
    problems.extend(crate::waits::check_shape(app));
    problems.extend(crate::parts::check_shape(app));
    for (i, agent) in get(app, "agents").and_then(Yaml::as_sequence).into_iter().flatten().enumerate() {
        for key in agent.as_mapping().into_iter().flatten().filter_map(|(k, _)| k.as_str()) {
            if !AGENT_KEYS.contains(&key) {
                problems.push(format!("In app.yaml, agent {} has `{key}`, which a suggested agent doesn't have. It may have {}.", i + 1, AGENT_KEYS.join(", ")));
            }
        }
        if !get(agent, "id").and_then(Yaml::as_str).is_some_and(is_a_plain_name) {
            problems.push(format!("In app.yaml, agent {} has no plain `id`. Name it in lower-case letters, such as `follow_up`.", i + 1));
        }
        if get(agent, "task").and_then(Yaml::as_str).is_none_or(|t| t.trim().is_empty()) {
            problems.push(format!("In app.yaml, agent {} has no `task`. Say what it does, in a sentence.", i + 1));
        }
    }
    problems
}

/// What's wrong with a list of names, such as a view's `columns`. One written as a single word would be read as none.
fn names_shape(y: &Yaml, key: &str, called: &str) -> Option<String> {
    let given = get(y, key).filter(|v| !v.is_null())?;
    if given.as_sequence().is_some_and(|names| names.iter().all(|n| n.as_str().is_some())) {
        return None;
    }
    let first = given.as_str().and_then(|s| s.split([',', ' ']).find(|w| !w.is_empty())).unwrap_or("name");
    Some(format!("In app.yaml, {called}'s `{key}` isn't a list of names. Write it as a list, such as `{key}: [{first}]`."))
}

/// What's wrong with a view's `sort`, which says what it's `by` and which way, and is left out if it's written any other
/// way.
fn sort_shape(entry: &Yaml, called: &str) -> Option<String> {
    let sort = get(entry, "sort").filter(|v| !v.is_null())?;
    let by = get(sort, "by").and_then(Yaml::as_str).filter(|by| !by.trim().is_empty());
    let keys = sort.as_mapping().is_some_and(|m| m.keys().all(|k| matches!(k.as_str(), Some("by" | "descending"))));
    if by.is_some() && keys && get(sort, "descending").is_none_or(|d| d.as_bool().is_some()) {
        return None;
    }
    let (name, down) = meant_sort(sort).unwrap_or(("name".to_string(), false));
    Some(format!("In app.yaml, {called}'s `sort` isn't written the way Sepia reads one. Write `sort: {{ by: {name}, descending: {down} }}`."))
}

/// Every word an app.yaml or the top of a pack's ontology.yaml may use, which the reference has to name.
#[cfg(test)]
pub(super) fn pack_words() -> Vec<&'static str> {
    [&VIEWS[..], &PACK_TOP_KEYS, &APP_KEYS, &ENTRY_KEYS, &QUEUE_KEYS, &WIDGET_KINDS, &WIDGET_KEYS, &AGENT_KEYS, &PERIODS].concat()
}

/// What a sort written another way meant, where it can be told: `score descending`, `-score` or `by: score, order: desc`.
fn meant_sort(sort: &Yaml) -> Option<(String, bool)> {
    let words = sort.as_str().or_else(|| get(sort, "by").and_then(Yaml::as_str))?;
    let name = words.trim_start_matches('-').split([' ', ',', ':']).find(|w| !w.is_empty())?;
    let down = words.starts_with('-') || serde_norway::to_string(sort).unwrap_or_default().to_lowercase().contains("desc");
    is_a_path(name).then(|| (name.to_string(), down))
}

/// The views of an app installed before Sepia refused a sort or a list written in a way it doesn't read, as they were
/// meant, so the app still works, updates and has its tabs changed.
pub(super) fn mend_views(entries: &mut Value) {
    let yaml = |v: &Value| serde_norway::to_value(v).unwrap_or(Yaml::Null);
    let lists = |of: &mut Value, keys: &[&str]| {
        let wrong: Vec<&str> = keys.iter().copied().filter(|key| names_shape(&yaml(of), key, "").is_some()).collect();
        if let Some(of) = of.as_object_mut() {
            wrong.iter().for_each(|key| drop(of.remove(*key)));
        }
    };
    for entry in entries.as_array_mut().into_iter().flatten() {
        lists(entry, &["of", "columns", "filters", "actions", "quick_actions"]);
        if sort_shape(&yaml(entry), "").is_some() {
            entry["sort"] = meant_sort(&yaml(&entry["sort"])).map_or(Value::Null, |(by, descending)| json!({ "by": by, "descending": descending }));
        }
        for widget in entry.get_mut("widgets").and_then(Value::as_array_mut).into_iter().flatten() {
            lists(widget, &["columns"]);
            if widget.get("sort").is_some_and(|s| s.as_str().is_none_or(|s| !is_a_path(s.trim()))) {
                let meant = meant_sort(&yaml(&widget["sort"]));
                widget["descending"] = json!(meant.as_ref().is_some_and(|(_, down)| *down));
                widget["sort"] = json!(meant.map(|(by, _)| by));
            }
            if widget.get("descending").is_some_and(|d| !d.is_boolean()) {
                widget["descending"] = json!(false);
            }
        }
    }
}

/// What's wrong with the keys that say how a view's records are worked: a calendar's `late`, `open` and `hours`, and a
/// table's or board's `quick_edit` and `queue_mode`.
fn worked_shape(entry: &Yaml, view: &str, called: &str) -> Vec<String> {
    let mut problems = Vec::new();
    for key in ["date", "hours"] {
        if view != "calendar" && get(entry, key).is_some() {
            problems.push(format!("In app.yaml, {called} has `{key}`, which only a calendar has. Take it out, or say `view: calendar`."));
        }
    }
    for key in ["late", "open"] {
        if !matches!(view, "calendar" | "board") && get(entry, key).is_some() {
            problems.push(format!("In app.yaml, {called} has `{key}`, which only a calendar or a board has. Take it out of the `{view}`."));
        }
    }
    for key in ["since", "owner", "sum"] {
        if view != "board" && get(entry, key).is_some() {
            problems.push(format!("In app.yaml, {called} has `{key}`, which only a board has. Take it out, or say `view: board`."));
        }
        if let Some(v) = get(entry, key)
            && v.as_str().is_none_or(|n| !is_a_path(n))
        {
            problems.push(format!("In app.yaml, {called}'s `{key}` isn't a name. Give one of its type's properties or functions, such as `stage_since`."));
        }
    }
    for key in ["late", "open"] {
        if let Some(v) = get(entry, key)
            && v.as_str().is_none_or(|n| !is_a_path(n))
        {
            problems.push(format!("In app.yaml, {called}'s `{key}` isn't a name. Give one of its type's yes-or-no properties or functions, such as `is_overdue`."));
        }
    }
    if get(entry, "hours").is_some_and(|h| h.as_bool().is_none()) {
        problems.push(format!("In app.yaml, {called}'s `hours` isn't yes or no. Say `hours: true` to show a week by the hour, or leave it out."));
    }
    for key in ["quick_edit", "queue_mode"] {
        if get(entry, key).is_some() && !matches!(view, "table" | "board") {
            problems.push(format!("In app.yaml, {called} has `{key}`, which only a table or a board has. Take it out of the `{view}`."));
        }
    }
    if let Some(fields) = get(entry, "quick_edit")
        && fields.as_sequence().is_none_or(|f| f.iter().any(|n| n.as_str().is_none_or(|n| !is_a_plain_name(n))))
    {
        problems.push(format!("In app.yaml, {called}'s `quick_edit` isn't a list of names. List the properties changed in place, such as `[stage, owner]`."));
    }
    if let Some(queue) = get(entry, "queue_mode") {
        match queue.as_mapping() {
            Some(m) => {
                for key in m.keys().filter_map(Yaml::as_str) {
                    if !QUEUE_KEYS.contains(&key) {
                        problems.push(format!("In app.yaml, {called}'s `queue_mode` has `{key}`, which a queue doesn't have. It may have {}.", QUEUE_KEYS.join(", ")));
                    }
                }
                for key in ["call", "log"] {
                    if get(queue, key).is_some_and(|v| v.as_str().is_none_or(|n| !is_a_path(n))) {
                        problems.push(format!("In app.yaml, {called}'s `queue_mode.{key}` isn't a name. Name one of its type's properties or actions."));
                    }
                }
            }
            None if queue.as_bool() == Some(true) => {}
            None => problems.push(format!("In app.yaml, {called}'s `queue_mode` is neither `true` nor a map. Say `queue_mode: true`, or give its `label`, `call` and `log`.")),
        }
    }
    problems
}

/// Whether a name is a path of plain names, such as `is_overdue` or `client.phone`.
fn is_a_path(name: &str) -> bool {
    !name.is_empty() && name.split('.').all(is_a_plain_name)
}

/// What's wrong with an overview's shape: its widgets, its period and its quick actions, whatever model it goes into.
fn overview_shape(entry: &Yaml, called: &str) -> Vec<String> {
    let mut problems = Vec::new();
    if let Some(period) = get(entry, "period")
        && period.as_str().is_none_or(|p| !PERIODS.contains(&p))
    {
        problems.push(format!("In app.yaml, {called} is read over a period Sepia doesn't offer. Say `period:` {}.", PERIODS.join(", ")));
    }
    for action in get(entry, "quick_actions").and_then(Yaml::as_sequence).into_iter().flatten() {
        if action.as_str().and_then(|a| a.split_once('.')).is_none_or(|(ty, name)| !is_a_type_name(ty) || !is_a_plain_name(name)) {
            problems.push(format!("In app.yaml, {called} has a quick action that isn't written `Type.action`, such as `Lead.new`."));
        }
    }
    let widgets = get(entry, "widgets").and_then(Yaml::as_sequence);
    if widgets.is_none_or(|w| w.is_empty()) {
        problems.push(format!("In app.yaml, {called} is an overview, so it needs `widgets`: the numbers, charts and lists it shows."));
    }
    for (i, widget) in widgets.into_iter().flatten().enumerate() {
        let which = format!("widget {} of {called}", i + 1);
        for key in widget.as_mapping().into_iter().flatten().filter_map(|(k, _)| k.as_str()) {
            if !WIDGET_KEYS.contains(&key) {
                problems.push(format!("In app.yaml, {which} has `{key}`, which a widget doesn't have. A widget may have {}.", WIDGET_KEYS.join(", ")));
            }
        }
        let kind = get(widget, "kind").and_then(Yaml::as_str).unwrap_or_default();
        if !WIDGET_KINDS.contains(&kind) {
            problems.push(format!("In app.yaml, {which} is a `{kind}`. Say `kind:` {}.", WIDGET_KINDS.join(", ")));
            continue;
        }
        if get(widget, "label").and_then(Yaml::as_str).is_none_or(|l| l.trim().is_empty()) {
            problems.push(format!("In app.yaml, {which} has no `label`. Give the title people see above it."));
        }
        if let Some(width) = get(widget, "width")
            && width.as_i64().is_none_or(|w| !WIDGET_WIDTHS.contains(&w))
        {
            problems.push(format!("In app.yaml, {which} is a width Sepia doesn't draw. Say `width:` 3, 4, 6 or 12, in twelfths of the tab."));
        }
        if let Some(limit) = get(widget, "limit")
            && limit.as_i64().is_none_or(|l| !(1..=MOST_LISTED).contains(&l))
        {
            problems.push(format!("In app.yaml, {which} lists a number of records Sepia doesn't. Say a `limit` from 1 to {MOST_LISTED}."));
        }
        problems.extend(names_shape(widget, "columns", &which));
        if get(widget, "sort").is_some_and(|s| s.as_str().is_none_or(|s| !is_a_path(s.trim()))) {
            problems.push(format!("In app.yaml, {which}'s `sort` isn't a name. A widget takes the name in `sort` and which way beside it: `sort: name` and `descending: true`."));
        }
        if get(widget, "descending").is_some_and(|d| d.as_bool().is_none()) {
            problems.push(format!("In app.yaml, {which}'s `descending` isn't yes or no. Say `descending: true` for the largest first, or leave it out."));
        }
        let has = |key: &str| get(widget, key).and_then(Yaml::as_str).is_some_and(|v| !v.trim().is_empty());
        if MEASURED.contains(&kind) && !has("measure") {
            problems.push(format!("In app.yaml, {which} is a {kind}, so it needs `measure`: one of the model's measures, written `Type.function`, or `Type.count`."));
        }
        if matches!(kind, "bars" | "table") && !has("by") {
            problems.push(format!("In app.yaml, {which} is {kind}, so it needs `by`: what its measure is broken down by."));
        }
        if kind == "line" && !has("dated_by") {
            problems.push(format!("In app.yaml, {which} is a line, so it needs `dated_by`: the date that places each record in time."));
        }
        if matches!(kind, "records" | "flags") && !has("type") {
            problems.push(format!("In app.yaml, {which} lists {kind}, so it needs `type`: whose."));
        }
        if get(widget, "compare").is_some() && !matches!(kind, "bars" | "line") {
            problems.push(format!("In app.yaml, {which} has `compare`, which only bars and a line draw. Take it out, or make it bars or a line."));
        }
    }
    problems
}
