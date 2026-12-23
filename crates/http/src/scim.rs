//! SCIM 2.0 (RFC 7643 and 7644), so the firm's identity provider, such as Entra ID or Okta, adds, changes and removes
//! people and groups here. It serves the parts a provider needs: `/scim/v2/Users` and
//! `/scim/v2/Groups` to create, get, list with a filter on one attribute (`userName eq "..."` and the like), replace
//! with `PUT`, change with `PATCH`, and delete, and `/scim/v2/ServiceProviderConfig` to say so.
//!
//! - **Signed in with the SCIM token** that someone who may manage made in Settings' Access (see `directory`), as a
//!   bearer token. Any other token, or none, is refused with 401, and nothing else is said.
//! - **Every call is on the audit log**, as `scim`: what was asked of which resource, and how it went, never a token.
//! - **People are ordinary accounts.** A person made over SCIM is a person account named from their `userName`, at the
//!   lowest level until their groups say more (see `directory`), with no password: they sign in with the provider. The
//!   `userName` is the account's link to the provider, which a sign-in is matched on. SCIM only ever sees people linked
//!   to the provider, so an account a manager made here and never linked, such as the first admin, is out of its reach.
//! - **Ending access is at once.** `active: false` or deleting a person ends every sign-in, token and live-update stream
//!   they have before the answer goes back. Deleting disables the account and unlinks it: it stays for the audit log.
//!   The last person who may manage Sepia is never deactivated or deleted this way.
//! - Attributes Sepia doesn't keep, such as a title or an address, are taken and dropped, so a provider that sends
//!   everything it has doesn't stop.

use sepia_engine::actors::{self, Actor};
use sepia_engine::directory::{self, store_failed};
use sepia_engine::engine::Engine;
use serde_json::{Map, Value, json};
use sepia_ontology::check::Need;
use std::collections::BTreeSet;

const USER: &str = "urn:ietf:params:scim:schemas:core:2.0:User";
const GROUP: &str = "urn:ietf:params:scim:schemas:core:2.0:Group";
const LIST: &str = "urn:ietf:params:scim:api:messages:2.0:ListResponse";
const ERROR: &str = "urn:ietf:params:scim:api:messages:2.0:Error";
const PATCH: &str = "urn:ietf:params:scim:api:messages:2.0:PatchOp";
const CONFIG: &str = "urn:ietf:params:scim:schemas:core:2.0:ServiceProviderConfig";

/// The most resources one page of a list holds.
const MOST_PER_PAGE: i64 = 200;
/// The longest text an attribute may hold.
const LONGEST: usize = 1024;

/// What a SCIM call answers: its status and its body.
pub type Answer = (u16, Value);

fn error(status: u16, scim_type: Option<&str>, detail: impl Into<String>) -> Answer {
    let mut body = json!({ "schemas": [ERROR], "status": status.to_string(), "detail": detail.into() });
    if let Some(t) = scim_type {
        body["scimType"] = json!(t);
    }
    (status, body)
}

fn failed(why: String) -> Answer {
    error(503, None, why)
}

/// The SCIM token's account, as it goes on the record: it reads only the directory, so it's cleared for nothing else.
fn scim_actor(id: &str) -> Actor {
    Actor { id: id.to_string(), kind: "service".to_string(), works_for: None, via: None, clearance: Need { level: 0, compartments: BTreeSet::new() } }
}

/// Answers one call to `/scim/v2/...`. `rest` is what follows `/scim/v2/`, with its query; `bearer` is the token given.
pub fn handle(engine: &mut Engine<'_>, method: &str, rest: &str, bearer: Option<&str>, body: Result<Value, Value>, source: &str) -> Answer {
    let (path, query) = rest.split_once('?').unwrap_or((rest, ""));
    let parts: Vec<String> = path.trim_matches('/').split('/').map(sepia_engine::oidc::decoded).collect();
    let resource = parts.first().cloned().unwrap_or_default();
    let id = parts.get(1).cloned();
    let recorded = json!({ "method": method, "resource": resource, "id": id, "source": source });
    if !bearer.is_some_and(|token| directory::is_scim_token(&mut engine.client, token)) {
        engine.log_helper(&scim_actor("anonymous"), "scim", &recorded, "not_authorised");
        return error(401, None, "Give the SCIM token Sepia made in Settings, Access, as a bearer token.");
    }
    let actor = scim_actor("scim:directory");
    if !engine.log_helper(&actor, "scim", &recorded, "asked") {
        return error(503, None, "This couldn't be put on the record, so it wasn't done. Try again in a minute.");
    }
    let answer = match body {
        Ok(body) => route(engine, method, &resource, id.as_deref(), parts.len(), query, &body),
        Err(_) if matches!(method, "POST" | "PUT" | "PATCH") => error(400, Some("invalidSyntax"), "The request isn't JSON, or is longer than 1 MB."),
        Err(_) => route(engine, method, &resource, id.as_deref(), parts.len(), query, &Value::Null),
    };
    let outcome = if answer.0 < 400 { "ok".to_string() } else { format!("refused_{}", answer.0) };
    engine.log_helper(&actor, "scim", &recorded, &outcome);
    answer
}

fn route(engine: &mut Engine<'_>, method: &str, resource: &str, id: Option<&str>, parts: usize, query: &str, body: &Value) -> Answer {
    if parts > 2 {
        return error(404, None, "There's no such resource.");
    }
    match (method, resource, id) {
        ("GET", "ServiceProviderConfig", None) => (200, service_provider_config()),
        ("GET", "Users", None) => list_users(engine, query),
        ("POST", "Users", None) => create_user(engine, body),
        ("GET", "Users", Some(id)) => get_user(engine, id),
        ("PUT", "Users", Some(id)) => replace_user(engine, id, body),
        ("PATCH", "Users", Some(id)) => patch_user(engine, id, body),
        ("DELETE", "Users", Some(id)) => delete_user(engine, id),
        ("GET", "Groups", None) => list_groups(engine, query),
        ("POST", "Groups", None) => create_group(engine, body),
        ("GET", "Groups", Some(id)) => get_group(engine, id, query),
        ("PUT", "Groups", Some(id)) => replace_group(engine, id, body),
        ("PATCH", "Groups", Some(id)) => patch_group(engine, id, body),
        ("DELETE", "Groups", Some(id)) => delete_group(engine, id),
        (_, "Users" | "Groups" | "ServiceProviderConfig", _) => error(405, None, "That isn't something SCIM does to this resource here."),
        _ => error(404, None, "There's no such resource. Sepia serves Users, Groups and ServiceProviderConfig."),
    }
}

fn service_provider_config() -> Value {
    json!({
        "schemas": [CONFIG],
        "documentationUri": "https://datatracker.ietf.org/doc/html/rfc7644",
        "patch": { "supported": true },
        "bulk": { "supported": false, "maxOperations": 0, "maxPayloadSize": 0 },
        "filter": { "supported": true, "maxResults": MOST_PER_PAGE },
        "changePassword": { "supported": false },
        "sort": { "supported": false },
        "etag": { "supported": false },
        "authenticationSchemes": [{ "type": "oauthbearertoken", "name": "Bearer token", "description": "The SCIM token made in Sepia's Settings, Access.", "primary": true }],
        "meta": { "resourceType": "ServiceProviderConfig", "location": "/scim/v2/ServiceProviderConfig" },
    })
}

fn param(query: &str, wanted: &str) -> Option<String> {
    query.split('&').filter_map(|p| p.split_once('=')).find(|(k, _)| k.eq_ignore_ascii_case(wanted)).map(|(_, v)| sepia_engine::oidc::decoded(v))
}

/// A filter on one attribute, `attribute eq "value"`, which is what providers send. Anything else is refused.
fn filter(query: &str, allowed: &[&str]) -> Result<Option<(String, String)>, Answer> {
    let Some(text) = param(query, "filter").map(|f| f.trim().to_string()).filter(|f| !f.is_empty()) else { return Ok(None) };
    let unsupported = || error(400, Some("invalidFilter"), format!("Sepia filters on one attribute at a time, as `attribute eq \"value\"`, where the attribute is {}.", allowed.join(" or ")));
    let mut words = text.splitn(3, ' ');
    let (Some(attribute), Some(op), Some(value)) = (words.next(), words.next(), words.next()) else { return Err(unsupported()) };
    let value = value.trim();
    if !op.eq_ignore_ascii_case("eq") || !value.starts_with('"') || !value.ends_with('"') || value.len() < 2 {
        return Err(unsupported());
    }
    let Some(attribute) = allowed.iter().find(|a| a.eq_ignore_ascii_case(attribute)) else { return Err(unsupported()) };
    Ok(Some((attribute.to_string(), value[1..value.len() - 1].replace("\\\"", "\"").replace("\\\\", "\\"))))
}

fn page(query: &str) -> (i64, i64) {
    let start = param(query, "startIndex").and_then(|s| s.parse::<i64>().ok()).unwrap_or(1).max(1);
    let count = param(query, "count").and_then(|s| s.parse::<i64>().ok()).unwrap_or(100).clamp(0, MOST_PER_PAGE);
    (start, count)
}

fn list(total: i64, start: i64, resources: Vec<Value>) -> Answer {
    (200, json!({ "schemas": [LIST], "totalResults": total, "startIndex": start, "itemsPerPage": resources.len(), "Resources": resources }))
}

fn text(value: &Value, what: &str) -> Result<Option<String>, Answer> {
    match value {
        Value::Null => Ok(None),
        Value::String(s) if s.len() > LONGEST || s.chars().any(char::is_control) => Err(error(400, Some("invalidValue"), format!("{what} is too long, or holds characters it can't."))),
        Value::String(s) => Ok(Some(s.trim().to_string()).filter(|s| !s.is_empty())),
        _ => Err(error(400, Some("invalidValue"), format!("{what} has to be text."))),
    }
}

fn boolean(value: &Value) -> Result<bool, Answer> {
    match value {
        Value::Bool(b) => Ok(*b),
        Value::String(s) if s.eq_ignore_ascii_case("true") => Ok(true),
        Value::String(s) if s.eq_ignore_ascii_case("false") => Ok(false),
        _ => Err(error(400, Some("invalidValue"), "`active` is true or false.")),
    }
}

// Users

/// A person as SCIM has them, while a change is worked out.
#[derive(Debug, Clone, Default)]
struct Person {
    id: String,
    user_name: String,
    idp_id: Option<String>,
    display_name: Option<String>,
    given_name: Option<String>,
    family_name: Option<String>,
    emails: Vec<Value>,
    active: bool,
    created: String,
    modified: String,
}

const PERSON: &str = "SELECT a.id, a.external_id, p.idp_id, p.display_name, p.given_name, p.family_name, COALESCE(p.emails, '[]'::jsonb), a.disabled_at IS NULL,
       COALESCE(p.created_at, a.created_at)::text, COALESCE(p.modified_at, a.created_at)::text
  FROM sepia.actors a LEFT JOIN sepia.directory_people p ON p.actor_id = a.id
 WHERE a.kind = 'person' AND a.external_id IS NOT NULL";

fn person_from(row: &postgres::Row) -> Person {
    Person {
        id: row.get(0),
        user_name: row.get(1),
        idp_id: row.get(2),
        display_name: row.get(3),
        given_name: row.get(4),
        family_name: row.get(5),
        emails: row.get::<_, Value>(6).as_array().cloned().unwrap_or_default(),
        active: row.get(7),
        created: row.get(8),
        modified: row.get(9),
    }
}

fn find_person(engine: &mut Engine<'_>, id: &str) -> Result<Option<Person>, Answer> {
    engine.client.query_opt(&format!("{PERSON} AND a.id = $1"), &[&id]).map(|r| r.as_ref().map(person_from)).map_err(|e| failed(store_failed(e)))
}

fn time(text: &str) -> String {
    // Postgres gives `2026-12-16 10:00:00.123+00`; SCIM wants RFC 3339.
    let t = text.replacen(' ', "T", 1);
    if t.ends_with("+00") { format!("{}Z", &t[..t.len() - 3]) } else { t }
}

fn user_json(engine: &mut Engine<'_>, p: &Person) -> Value {
    let groups: Vec<Value> = engine
        .client
        .query("SELECT g.id, g.display_name FROM sepia.directory_groups g JOIN sepia.directory_members m ON m.group_id = g.id WHERE m.actor_id = $1 ORDER BY g.display_name", &[&p.id])
        .unwrap_or_default()
        .iter()
        .map(|r| json!({ "value": r.get::<_, String>(0), "display": r.get::<_, String>(1), "$ref": format!("/scim/v2/Groups/{}", r.get::<_, String>(0)) }))
        .collect();
    let mut name = Map::new();
    if let Some(g) = &p.given_name {
        name.insert("givenName".into(), json!(g));
    }
    if let Some(f) = &p.family_name {
        name.insert("familyName".into(), json!(f));
    }
    let mut user = json!({
        "schemas": [USER],
        "id": p.id,
        "userName": p.user_name,
        "active": p.active,
        "emails": p.emails,
        "groups": groups,
        "meta": { "resourceType": "User", "created": time(&p.created), "lastModified": time(&p.modified), "location": format!("/scim/v2/Users/{}", p.id) },
    });
    if !name.is_empty() {
        user["name"] = Value::Object(name);
    }
    if let Some(d) = &p.display_name {
        user["displayName"] = json!(d);
    }
    if let Some(x) = &p.idp_id {
        user["externalId"] = json!(x);
    }
    user
}

fn list_users(engine: &mut Engine<'_>, query: &str) -> Answer {
    let filtered = match filter(query, &["userName", "externalId", "id"]) {
        Ok(f) => f,
        Err(refused) => return refused,
    };
    let (start, count) = page(query);
    let (clause, value) = match &filtered {
        Some((attribute, value)) if attribute == "userName" => (" AND lower(a.external_id) = lower($1)", value.clone()),
        Some((attribute, value)) if attribute == "externalId" => (" AND p.idp_id = $1", value.clone()),
        Some((_, value)) => (" AND a.id = $1", value.clone()),
        None => (" AND $1 = $1", String::new()),
    };
    let total: i64 = match engine.client.query_one(&format!("SELECT count(*) FROM ({PERSON}{clause}) x"), &[&value]) {
        Ok(row) => row.get(0),
        Err(e) => return failed(store_failed(e)),
    };
    let rows = match engine.client.query(&format!("{PERSON}{clause} ORDER BY a.id OFFSET $2 LIMIT $3"), &[&value, &(start - 1), &count]) {
        Ok(rows) => rows,
        Err(e) => return failed(store_failed(e)),
    };
    let people: Vec<Person> = rows.iter().map(person_from).collect();
    let resources = people.iter().map(|p| user_json(engine, p)).collect();
    list(total, start, resources)
}

fn get_user(engine: &mut Engine<'_>, id: &str) -> Answer {
    match find_person(engine, id) {
        Ok(Some(p)) => (200, user_json(engine, &p)),
        Ok(None) => error(404, None, "There's no such user."),
        Err(refused) => refused,
    }
}

/// Sets one attribute of a person from a PATCH or a whole body. Attributes Sepia doesn't keep are dropped.
fn set_attribute(p: &mut Person, path: &str, value: &Value, removing: bool) -> Result<(), Answer> {
    let value = if removing { &Value::Null } else { value };
    let lower = path.to_ascii_lowercase();
    let lower = lower.strip_prefix(&format!("{}:", USER.to_ascii_lowercase())).unwrap_or(&lower).to_string();
    match lower.as_str() {
        "username" => {
            p.user_name = text(value, "userName")?.ok_or_else(|| error(400, Some("invalidValue"), "A user needs a userName."))?;
        }
        "externalid" => p.idp_id = text(value, "externalId")?,
        "displayname" => p.display_name = text(value, "displayName")?,
        "name.givenname" => p.given_name = text(value, "name.givenName")?,
        "name.familyname" => p.family_name = text(value, "name.familyName")?,
        "name" => {
            p.given_name = text(&value["givenName"], "name.givenName")?;
            p.family_name = text(&value["familyName"], "name.familyName")?;
        }
        "active" if !removing => p.active = boolean(value)?,
        "emails" => {
            let emails = match value {
                Value::Null => Vec::new(),
                Value::Array(list) => list.clone(),
                one @ Value::Object(_) => vec![one.clone()],
                _ => return Err(error(400, Some("invalidValue"), "`emails` is a list.")),
            };
            for email in &emails {
                text(&email["value"], "An email's value")?;
            }
            p.emails = emails.into_iter().filter(|e| e["value"].is_string()).map(|e| json!({ "value": e["value"], "type": e["type"], "primary": e["primary"] == true })).collect();
        }
        // Entra sends the work address as `emails[type eq "work"].value`.
        path if path.starts_with("emails[type eq ") && path.ends_with("].value") => {
            let kind = path.trim_start_matches("emails[type eq ").trim_end_matches("].value").trim_matches('"').to_string();
            p.emails.retain(|e| e["type"].as_str().map(str::to_ascii_lowercase).as_deref() != Some(kind.as_str()));
            if let Some(address) = text(value, "An email's value")? {
                p.emails.push(json!({ "value": address, "type": kind, "primary": p.emails.is_empty() }));
            }
        }
        _ => {}
    }
    Ok(())
}

/// Sets everything a whole body gives, as creating and replacing do.
fn set_all(p: &mut Person, body: &Value) -> Result<(), Answer> {
    let Some(object) = body.as_object() else { return Err(error(400, Some("invalidSyntax"), "Send the user as a JSON object.")) };
    p.idp_id = None;
    p.display_name = None;
    p.given_name = None;
    p.family_name = None;
    p.emails = Vec::new();
    for (key, value) in object {
        if key != "schemas" && key != "id" && key != "meta" && key != "groups" {
            set_attribute(p, key, value, false)?;
        }
    }
    if p.user_name.is_empty() {
        return Err(error(400, Some("invalidValue"), "A user needs a userName."));
    }
    Ok(())
}

/// An account's id made from a `userName`: the part before any `@`, as a sign-in name, with a number after it if it's
/// taken.
fn new_id(engine: &mut Engine<'_>, user_name: &str) -> Result<String, Answer> {
    let local = user_name.split('@').next().unwrap_or_default().to_lowercase();
    let mut base: String = local.chars().map(|c| if c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '-' | '_') { c } else { '-' }).collect();
    base = base.trim_start_matches(|c: char| !c.is_ascii_lowercase()).chars().take(56).collect();
    if base.is_empty() {
        base = "person".to_string();
    }
    for n in 1..1000 {
        let id = if n == 1 { base.clone() } else { format!("{base}-{n}") };
        if id == sepia_engine::health::SEPIA {
            continue;
        }
        let taken = engine.client.query_opt("SELECT 1 FROM sepia.actors WHERE id = $1", &[&id]).map_err(|e| failed(store_failed(e)))?.is_some();
        if !taken {
            return Ok(id);
        }
    }
    Err(error(409, Some("uniqueness"), "No account name could be made from this userName. Give the person a sign-in name here first."))
}

/// Whether a `userName` is free for this person: no other account is linked to it, in any case.
fn user_name_free(engine: &mut Engine<'_>, user_name: &str, except: Option<&str>) -> Result<bool, Answer> {
    Ok(engine
        .client
        .query_opt("SELECT 1 FROM sepia.actors WHERE lower(external_id) = lower($1) AND id IS DISTINCT FROM $2", &[&user_name, &except])
        .map_err(|e| failed(store_failed(e)))?
        .is_none())
}

/// Keeps what SCIM gives about a person: their link, and what `directory_people` holds.
fn keep(engine: &mut Engine<'_>, p: &Person) -> Result<(), Answer> {
    let emails = json!(p.emails);
    engine
        .client
        .execute("UPDATE sepia.actors SET external_id = $2 WHERE id = $1", &[&p.id, &p.user_name])
        .map_err(|e| if e.code() == Some(&postgres::error::SqlState::UNIQUE_VIOLATION) { error(409, Some("uniqueness"), "Another user already has this userName.") } else { failed(store_failed(e)) })?;
    engine
        .client
        .execute(
            "INSERT INTO sepia.directory_people (actor_id, idp_id, display_name, given_name, family_name, emails) VALUES ($1, $2, $3, $4, $5, $6)
             ON CONFLICT (actor_id) DO UPDATE SET idp_id = EXCLUDED.idp_id, display_name = EXCLUDED.display_name, given_name = EXCLUDED.given_name,
               family_name = EXCLUDED.family_name, emails = EXCLUDED.emails, modified_at = now()",
            &[&p.id, &p.idp_id, &p.display_name, &p.given_name, &p.family_name, &emails],
        )
        .map_err(|e| failed(store_failed(e)))?;
    Ok(())
}

/// Makes a person active or not. Deactivating ends everything they sign in with at once, and is refused for the last
/// person who may manage Sepia.
fn set_active(engine: &mut Engine<'_>, id: &str, was: bool, now: bool) -> Result<(), Answer> {
    if was == now {
        return Ok(());
    }
    if now {
        engine.client.execute("UPDATE sepia.actors SET disabled_at = NULL WHERE id = $1", &[&id]).map_err(|e| failed(store_failed(e)))?;
        sepia_engine::managed::mail::person_changed(engine, &sepia_engine::managed::mail::sepia());
        return Ok(());
    }
    last_manager_refused(engine, id)?;
    directory::end_access(engine, id, true).map_err(failed)
}

fn last_manager_refused(engine: &mut Engine<'_>, id: &str) -> Result<(), Answer> {
    if directory::is_last_manager(engine, id).map_err(failed)? {
        return Err(error(400, Some("mutability"), "This is the last person who may manage Sepia, so they can't be deactivated or removed. Let someone else manage it first."));
    }
    Ok(())
}

/// Writes a changed person, and applies their groups.
fn save(engine: &mut Engine<'_>, before: &Person, after: &Person) -> Answer {
    if !after.user_name.eq_ignore_ascii_case(&before.user_name) {
        match user_name_free(engine, &after.user_name, Some(&after.id)) {
            Ok(true) => {}
            Ok(false) => return error(409, Some("uniqueness"), "Another user already has this userName."),
            Err(refused) => return refused,
        }
    }
    if let Err(refused) = set_active(engine, &after.id, before.active, after.active).and_then(|()| keep(engine, after)) {
        return refused;
    }
    if let Err(why) = directory::sync_person(engine, &after.id) {
        return failed(why);
    }
    get_user(engine, &after.id)
}

fn create_user(engine: &mut Engine<'_>, body: &Value) -> Answer {
    let mut p = Person { active: true, ..Person::default() };
    if let Err(refused) = set_all(&mut p, body) {
        return refused;
    }
    match user_name_free(engine, &p.user_name, None) {
        Ok(true) => {}
        Ok(false) => return error(409, Some("uniqueness"), "A user with this userName is here already. Find them with a filter on userName."),
        Err(refused) => return refused,
    }
    p.id = match new_id(engine, &p.user_name) {
        Ok(id) => id,
        Err(refused) => return refused,
    };
    let lowest = engine.compiled.ontology.levels.first().cloned().unwrap_or_default();
    // The account's token is made and thrown away: a person made here signs in with the provider.
    if let Err(e) = actors::add(&mut engine.client, &engine.compiled.ontology, &p.id, "person", &lowest, &[], None) {
        return failed(store_failed(e));
    }
    if let Err(refused) = keep(engine, &p) {
        return refused;
    }
    if !p.active && let Err(refused) = set_active(engine, &p.id, true, false) {
        return refused;
    }
    if let Err(why) = directory::sync_person(engine, &p.id) {
        return failed(why);
    }
    sepia_engine::managed::mail::person_changed(engine, &sepia_engine::managed::mail::sepia());
    match get_user(engine, &p.id) {
        (200, user) => (201, user),
        other => other,
    }
}

fn replace_user(engine: &mut Engine<'_>, id: &str, body: &Value) -> Answer {
    let before = match find_person(engine, id) {
        Ok(Some(p)) => p,
        Ok(None) => return error(404, None, "There's no such user."),
        Err(refused) => return refused,
    };
    let mut after = before.clone();
    if let Err(refused) = set_all(&mut after, body) {
        return refused;
    }
    save(engine, &before, &after)
}

/// The operations of a PATCH, each with its `op` in lower case.
fn operations(body: &Value) -> Result<Vec<(String, Option<String>, Value)>, Answer> {
    let Some(ops) = body["Operations"].as_array().or_else(|| body["operations"].as_array()) else {
        return Err(error(400, Some("invalidSyntax"), format!("A PATCH sends `Operations`, as {PATCH} says.")));
    };
    ops.iter()
        .map(|op| {
            let kind = op["op"].as_str().unwrap_or_default().to_ascii_lowercase();
            if !["add", "replace", "remove"].contains(&kind.as_str()) {
                return Err(error(400, Some("invalidSyntax"), "Each operation's `op` is add, replace or remove."));
            }
            Ok((kind, op["path"].as_str().map(str::to_string).filter(|p| !p.is_empty()), op["value"].clone()))
        })
        .collect()
}

fn patch_user(engine: &mut Engine<'_>, id: &str, body: &Value) -> Answer {
    let before = match find_person(engine, id) {
        Ok(Some(p)) => p,
        Ok(None) => return error(404, None, "There's no such user."),
        Err(refused) => return refused,
    };
    let ops = match operations(body) {
        Ok(ops) => ops,
        Err(refused) => return refused,
    };
    let mut after = before.clone();
    for (kind, path, value) in ops {
        let removing = kind == "remove";
        let done = match (path, &value) {
            (Some(path), value) => set_attribute(&mut after, &path, value, removing),
            // Okta sends a change with no path, as an object of attributes.
            (None, Value::Object(object)) if !removing => object.iter().try_for_each(|(k, v)| set_attribute(&mut after, k, v, false)),
            (None, _) => Err(error(400, Some("noTarget"), "An operation without a path sends an object of attributes.")),
        };
        if let Err(refused) = done {
            return refused;
        }
    }
    save(engine, &before, &after)
}

fn delete_user(engine: &mut Engine<'_>, id: &str) -> Answer {
    match find_person(engine, id) {
        Ok(Some(_)) => {}
        Ok(None) => return error(404, None, "There's no such user."),
        Err(refused) => return refused,
    }
    if let Err(refused) = last_manager_refused(engine, id) {
        return refused;
    }
    if let Err(why) = directory::end_access(engine, id, true) {
        return failed(why);
    }
    // The account stays, disabled, for the audit log; the link and what SCIM kept go.
    let unlinked = (|| -> Result<(), postgres::Error> {
        let mut txn = engine.client.transaction()?;
        txn.execute("DELETE FROM sepia.directory_members WHERE actor_id = $1", &[&id])?;
        txn.execute("DELETE FROM sepia.directory_people WHERE actor_id = $1", &[&id])?;
        txn.execute("DELETE FROM sepia.sign_in_groups WHERE actor_id = $1", &[&id])?;
        txn.execute("UPDATE sepia.actors SET external_id = NULL WHERE id = $1", &[&id])?;
        txn.commit()
    })();
    match unlinked {
        Ok(()) => (204, Value::Null),
        Err(e) => failed(store_failed(e)),
    }
}

// Groups

fn new_group_id() -> Result<String, Answer> {
    let mut b = [0u8; 16];
    getrandom::fill(&mut b).map_err(|_| error(503, None, "An id couldn't be made just now. Try again."))?;
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let hex: String = b.iter().map(|x| format!("{x:02x}")).collect();
    Ok(format!("{}-{}-{}-{}-{}", &hex[0..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..32]))
}

const GROUP_ROW: &str = "SELECT id, display_name, idp_id, created_at::text, modified_at::text FROM sepia.directory_groups";

fn group_json(engine: &mut Engine<'_>, row: &postgres::Row, members: bool) -> Value {
    let id: String = row.get(0);
    let mut group = json!({
        "schemas": [GROUP],
        "id": id,
        "displayName": row.get::<_, String>(1),
        "meta": { "resourceType": "Group", "created": time(&row.get::<_, String>(3)), "lastModified": time(&row.get::<_, String>(4)), "location": format!("/scim/v2/Groups/{id}") },
    });
    if let Some(x) = row.get::<_, Option<String>>(2) {
        group["externalId"] = json!(x);
    }
    if members {
        let list: Vec<Value> = engine
            .client
            .query("SELECT a.id, a.external_id FROM sepia.directory_members m JOIN sepia.actors a ON a.id = m.actor_id WHERE m.group_id = $1 ORDER BY a.id", &[&id])
            .unwrap_or_default()
            .iter()
            .map(|r| json!({ "value": r.get::<_, String>(0), "display": r.get::<_, Option<String>>(1), "$ref": format!("/scim/v2/Users/{}", r.get::<_, String>(0)) }))
            .collect();
        group["members"] = json!(list);
    }
    group
}

/// Whether a list leaves out members, as providers ask when they only want to find a group.
fn without_members(query: &str) -> bool {
    param(query, "excludedAttributes").is_some_and(|a| a.split(',').any(|x| x.trim().eq_ignore_ascii_case("members")))
}

fn list_groups(engine: &mut Engine<'_>, query: &str) -> Answer {
    let filtered = match filter(query, &["displayName", "externalId", "id"]) {
        Ok(f) => f,
        Err(refused) => return refused,
    };
    let (start, count) = page(query);
    let (clause, value) = match &filtered {
        Some((a, v)) if a == "displayName" => (" WHERE lower(display_name) = lower($1)", v.clone()),
        Some((a, v)) if a == "externalId" => (" WHERE idp_id = $1", v.clone()),
        Some((_, v)) => (" WHERE id = $1", v.clone()),
        None => (" WHERE $1 = $1", String::new()),
    };
    let total: i64 = match engine.client.query_one(&format!("SELECT count(*) FROM ({GROUP_ROW}{clause}) x"), &[&value]) {
        Ok(row) => row.get(0),
        Err(e) => return failed(store_failed(e)),
    };
    let rows = match engine.client.query(&format!("{GROUP_ROW}{clause} ORDER BY lower(display_name), id OFFSET $2 LIMIT $3"), &[&value, &(start - 1), &count]) {
        Ok(rows) => rows,
        Err(e) => return failed(store_failed(e)),
    };
    let members = !without_members(query);
    let resources = rows.iter().map(|r| group_json(engine, r, members)).collect();
    list(total, start, resources)
}

fn get_group(engine: &mut Engine<'_>, id: &str, query: &str) -> Answer {
    match engine.client.query_opt(&format!("{GROUP_ROW} WHERE id = $1"), &[&id]) {
        Ok(Some(row)) => (200, group_json(engine, &row, !without_members(query))),
        Ok(None) => error(404, None, "There's no such group."),
        Err(e) => failed(store_failed(e)),
    }
}

/// The accounts a list of members names, each a person linked to the provider. One that isn't is refused.
fn member_ids(engine: &mut Engine<'_>, value: &Value) -> Result<Vec<String>, Answer> {
    let list = match value {
        Value::Array(list) => list.clone(),
        Value::Null => Vec::new(),
        one => vec![one.clone()],
    };
    let mut ids = Vec::new();
    for member in list {
        let id = member["value"].as_str().unwrap_or_default().to_string();
        let found = engine
            .client
            .query_opt("SELECT 1 FROM sepia.actors WHERE id = $1 AND kind = 'person' AND external_id IS NOT NULL", &[&id])
            .map_err(|e| failed(store_failed(e)))?
            .is_some();
        if !found {
            return Err(error(400, Some("invalidValue"), "A member isn't a user here. Provision the user first, then add them to the group."));
        }
        ids.push(id);
    }
    Ok(ids)
}

fn members_of(engine: &mut Engine<'_>, group: &str) -> Result<BTreeSet<String>, Answer> {
    Ok(engine
        .client
        .query("SELECT actor_id FROM sepia.directory_members WHERE group_id = $1", &[&group])
        .map_err(|e| failed(store_failed(e)))?
        .iter()
        .map(|r| r.get(0))
        .collect())
}

/// A group as a change leaves it.
struct GroupChange {
    name: String,
    idp_id: Option<String>,
    members: BTreeSet<String>,
}

/// Writes a group and its members, then applies groups again for everyone who joined or left it, or was in it when its
/// name changed.
fn save_group(engine: &mut Engine<'_>, id: &str, before: &BTreeSet<String>, after: &GroupChange, created: bool) -> Answer {
    let written = (|| -> Result<(), postgres::Error> {
        let mut txn = engine.client.transaction()?;
        if created {
            txn.execute("INSERT INTO sepia.directory_groups (id, display_name, idp_id) VALUES ($1, $2, $3)", &[&id, &after.name, &after.idp_id])?;
        } else {
            txn.execute("UPDATE sepia.directory_groups SET display_name = $2, idp_id = $3, modified_at = now() WHERE id = $1", &[&id, &after.name, &after.idp_id])?;
        }
        for gone in before.difference(&after.members) {
            txn.execute("DELETE FROM sepia.directory_members WHERE group_id = $1 AND actor_id = $2", &[&id, gone])?;
        }
        for joined in after.members.difference(before) {
            txn.execute("INSERT INTO sepia.directory_members (group_id, actor_id) VALUES ($1, $2) ON CONFLICT DO NOTHING", &[&id, joined])?;
        }
        txn.commit()
    })();
    if let Err(e) = written {
        return failed(store_failed(e));
    }
    let touched: BTreeSet<&String> = before.union(&after.members).collect();
    for person in touched {
        if let Err(why) = directory::sync_person(engine, person) {
            return failed(why);
        }
    }
    match get_group(engine, id, "") {
        (200, group) if created => (201, group),
        other => other,
    }
}

fn group_body(engine: &mut Engine<'_>, body: &Value) -> Result<GroupChange, Answer> {
    let name = text(&body["displayName"], "displayName")?.ok_or_else(|| error(400, Some("invalidValue"), "A group needs a displayName."))?;
    let idp_id = text(&body["externalId"], "externalId")?;
    let members = member_ids(engine, &body["members"])?.into_iter().collect();
    Ok(GroupChange { name, idp_id, members })
}

fn create_group(engine: &mut Engine<'_>, body: &Value) -> Answer {
    let change = match group_body(engine, body) {
        Ok(c) => c,
        Err(refused) => return refused,
    };
    let taken = engine.client.query_opt("SELECT 1 FROM sepia.directory_groups WHERE lower(display_name) = lower($1)", &[&change.name]);
    match taken {
        Ok(Some(_)) => return error(409, Some("uniqueness"), "A group with this displayName is here already. Find it with a filter on displayName."),
        Ok(None) => {}
        Err(e) => return failed(store_failed(e)),
    }
    let id = match new_group_id() {
        Ok(id) => id,
        Err(refused) => return refused,
    };
    save_group(engine, &id, &BTreeSet::new(), &change, true)
}

fn existing_group(engine: &mut Engine<'_>, id: &str) -> Result<(GroupChange, BTreeSet<String>), Answer> {
    let row = engine
        .client
        .query_opt("SELECT display_name, idp_id FROM sepia.directory_groups WHERE id = $1", &[&id])
        .map_err(|e| failed(store_failed(e)))?
        .ok_or_else(|| error(404, None, "There's no such group."))?;
    let members = members_of(engine, id)?;
    Ok((GroupChange { name: row.get(0), idp_id: row.get(1), members: members.clone() }, members))
}

fn replace_group(engine: &mut Engine<'_>, id: &str, body: &Value) -> Answer {
    let before = match existing_group(engine, id) {
        Ok((_, members)) => members,
        Err(refused) => return refused,
    };
    match group_body(engine, body) {
        Ok(change) => save_group(engine, id, &before, &change, false),
        Err(refused) => refused,
    }
}

fn patch_group(engine: &mut Engine<'_>, id: &str, body: &Value) -> Answer {
    let (mut change, before) = match existing_group(engine, id) {
        Ok(found) => found,
        Err(refused) => return refused,
    };
    let ops = match operations(body) {
        Ok(ops) => ops,
        Err(refused) => return refused,
    };
    for (kind, path, value) in ops {
        let lower = path.as_deref().map(str::to_ascii_lowercase);
        let done: Result<(), Answer> = (|| {
            match (kind.as_str(), lower.as_deref()) {
                ("add", Some("members")) => change.members.extend(member_ids(engine, &value)?),
                ("replace", Some("members")) => change.members = member_ids(engine, &value)?.into_iter().collect(),
                ("remove", Some("members")) if value.is_null() => change.members.clear(),
                ("remove", Some("members")) => {
                    let gone: Vec<String> = match &value {
                        Value::Array(list) => list.iter().filter_map(|m| m["value"].as_str().map(str::to_string)).collect(),
                        _ => Vec::new(),
                    };
                    change.members.retain(|m| !gone.contains(m));
                }
                // `members[value eq "ID"]`, as Entra and Okta remove one member.
                ("remove", Some(p)) if p.starts_with("members[value eq ") => {
                    let original = path.as_deref().unwrap_or_default();
                    let who = original["members[value eq ".len()..].trim_end_matches(']').trim().trim_matches('"').to_string();
                    change.members.remove(&who);
                }
                ("add" | "replace", Some("displayname")) => {
                    change.name = text(&value, "displayName")?.ok_or_else(|| error(400, Some("invalidValue"), "A group needs a displayName."))?;
                }
                ("add" | "replace", Some("externalid")) => change.idp_id = text(&value, "externalId")?,
                ("remove", Some("externalid")) => change.idp_id = None,
                ("add" | "replace", None) => {
                    if let Some(name) = value.get("displayName") {
                        change.name = text(name, "displayName")?.ok_or_else(|| error(400, Some("invalidValue"), "A group needs a displayName."))?;
                    }
                    if let Some(x) = value.get("externalId") {
                        change.idp_id = text(x, "externalId")?;
                    }
                    if let Some(members) = value.get("members") {
                        let ids = member_ids(engine, members)?;
                        if kind == "replace" {
                            change.members = ids.into_iter().collect();
                        } else {
                            change.members.extend(ids);
                        }
                    }
                }
                _ => return Err(error(400, Some("noTarget"), "Sepia changes a group's displayName, externalId and members.")),
            }
            Ok(())
        })();
        if let Err(refused) = done {
            return refused;
        }
    }
    save_group(engine, id, &before, &change, false)
}

fn delete_group(engine: &mut Engine<'_>, id: &str) -> Answer {
    let before = match existing_group(engine, id) {
        Ok((_, members)) => members,
        Err(refused) => return refused,
    };
    if let Err(e) = engine.client.execute("DELETE FROM sepia.directory_groups WHERE id = $1", &[&id]) {
        return failed(store_failed(e));
    }
    for person in &before {
        if let Err(why) = directory::sync_person(engine, person) {
            return failed(why);
        }
    }
    (204, Value::Null)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_filter_is_one_attribute_equal_to_one_value() {
        let f = |q: &str| filter(&format!("filter={}", q.replace(' ', "%20").replace('"', "%22")), &["userName", "externalId"]);
        assert_eq!(f(r#"userName eq "ada@acme.example""#).unwrap(), Some(("userName".to_string(), "ada@acme.example".to_string())));
        assert_eq!(f(r#"USERNAME EQ "a b""#).unwrap(), Some(("userName".to_string(), "a b".to_string())));
        assert!(f(r#"userName co "ada""#).is_err());
        assert!(f(r#"title eq "x""#).is_err());
        assert!(f(r#"userName eq ada"#).is_err());
        assert_eq!(filter("count=5", &["userName"]).unwrap(), None);
    }

    #[test]
    fn entras_and_oktas_ways_of_setting_a_user_are_both_taken() {
        let mut p = Person { user_name: "ada@acme.example".into(), active: true, ..Person::default() };
        set_attribute(&mut p, "active", &json!("False"), false).unwrap();
        assert!(!p.active);
        set_attribute(&mut p, "emails[type eq \"work\"].value", &json!("ada@acme.example"), false).unwrap();
        assert_eq!(p.emails[0]["value"], "ada@acme.example");
        set_attribute(&mut p, "name.givenName", &json!("Ada"), false).unwrap();
        set_attribute(&mut p, "urn:ietf:params:scim:schemas:extension:enterprise:2.0:User:department", &json!("Ops"), false).unwrap();
        assert_eq!(p.given_name.as_deref(), Some("Ada"));
        assert!(set_attribute(&mut p, "active", &json!("maybe"), false).is_err());
        assert!(set_attribute(&mut p, "userName", &Value::Null, false).is_err());
    }

    #[test]
    fn times_are_rfc_3339() {
        assert_eq!(time("2026-12-16 10:00:00.5+00"), "2026-12-16T10:00:00.5Z");
    }
}
