//! The firm's directory: what its identity provider says about people, and what Sepia does with it.
//!
//! - **Groups decide clearance, once they're mapped.** Settings' Access maps a group, by its name or its provider id,
//!   to a role and the most its members are cleared for. Once any group is mapped, a person the provider keeps here
//!   (provisioned over SCIM, or whose sign-in named their groups) is cleared for exactly what their mapped groups give
//!   together: the highest level among them and every compartment any of them gives. A group that isn't mapped gives
//!   nothing, so a person is never raised above what their groups map to. A person nobody's provider keeps, such as the
//!   first admin, is left as a manager set them.
//! - **Access ends at once.** Deactivating or deleting a person over SCIM, or their losing a group at sign-in, ends
//!   every browser sign-in they have, every live-update stream they have open on any server, and their token, so an
//!   MCP or API client gets 401 on its next call. A person who is only lowered keeps their sign-ins, which read at the
//!   new clearance from the next request, and their streams end so the page reconnects at it.
//! - **Nobody is locked out.** Nothing here lowers, disables or deletes the last person who may manage Sepia: it's
//!   refused, and the refusal is on the record.
//! - **The SCIM token** is made by Sepia, shown once, and sealed under `SEPIA_SECRETS_KEY` in the slot
//!   `SEPIA_KEY_SCIM_TOKEN`, for SCIM alone. The variable wins when it's set. Only someone who may manage reads where
//!   it comes from or makes a new one, and every look and change is on the record.

use crate::actors::{self, Actor};
use crate::engine::Engine;
use crate::manager::may_manage;
use sepia_gateway::{keys, sealed};
use serde_json::{Value, json};
use std::collections::BTreeSet;

/// The slot the SCIM token is sealed in, named like the variable that wins over it.
pub const SCIM_SLOT: &str = "SEPIA_KEY_SCIM_TOKEN";
/// The one use the sealed SCIM token opens for.
pub const SCIM_USE: &str = "scim";
/// The shortest SCIM token Sepia takes from its variable.
const SHORTEST_TOKEN: usize = 32;

fn no(code: &str, message: impl Into<String>, fix: impl Into<String>) -> Value {
    json!({ "error": code, "message": message.into(), "fix": fix.into() })
}

/// What the store failing is shown as. Why goes to the server's log.
pub fn store_failed(e: impl std::fmt::Display) -> String {
    eprintln!("sepia: the store failed while changing the directory: {e}");
    "Sepia couldn't reach its store, so nothing was changed. Try again in a minute. If it goes on, whoever runs Sepia should check the store is running.".to_string()
}

/// One group's mapping, as Access sets it.
#[derive(Debug, Clone)]
pub struct Mapping {
    pub group: String,
    pub role: Option<String>,
    pub level: String,
    pub compartments: Vec<String>,
}

pub fn mappings(client: &mut postgres::Client) -> Result<Vec<Mapping>, postgres::Error> {
    Ok(client
        .query("SELECT group_name, role, level, compartments FROM sepia.group_mappings ORDER BY group_name", &[])?
        .iter()
        .map(|r| Mapping { group: r.get(0), role: r.get(1), level: r.get(2), compartments: r.get(3) })
        .collect())
}

/// Every name a person's groups go by: each SCIM group's name and provider id, and what their last sign-in's `groups`
/// claim named. Compared without case.
pub fn groups_of(client: &mut postgres::Client, id: &str) -> Result<BTreeSet<String>, postgres::Error> {
    let mut names = BTreeSet::new();
    for row in client.query(
        "SELECT g.display_name, g.idp_id FROM sepia.directory_groups g JOIN sepia.directory_members m ON m.group_id = g.id WHERE m.actor_id = $1",
        &[&id],
    )? {
        names.insert(row.get::<_, String>(0).to_lowercase());
        if let Some(idp) = row.get::<_, Option<String>>(1) {
            names.insert(idp.to_lowercase());
        }
    }
    if let Some(row) = client.query_opt("SELECT groups FROM sepia.sign_in_groups WHERE actor_id = $1", &[&id])? {
        names.extend(row.get::<_, Vec<String>>(0).into_iter().map(|g| g.to_lowercase()));
    }
    Ok(names)
}

/// Whether the provider keeps this person: they were provisioned over SCIM, or a sign-in named their groups.
fn kept_by_provider(client: &mut postgres::Client, id: &str) -> Result<bool, postgres::Error> {
    Ok(client
        .query_opt(
            "SELECT 1 FROM sepia.actors a WHERE a.id = $1 AND a.kind = 'person'
               AND (EXISTS (SELECT 1 FROM sepia.directory_people p WHERE p.actor_id = a.id) OR EXISTS (SELECT 1 FROM sepia.sign_in_groups s WHERE s.actor_id = a.id))",
            &[&id],
        )?
        .is_some())
}

/// What a person's groups give: the highest level among their mapped groups, every compartment any gives, and the role
/// of the highest of them that names one. No mapped group gives the lowest level, no compartments and no role.
pub fn ceiling(levels: &[String], mappings: &[Mapping], groups: &BTreeSet<String>) -> (usize, Vec<String>, Option<String>) {
    let mut matched: Vec<(&Mapping, usize)> =
        mappings.iter().filter(|m| groups.contains(&m.group.to_lowercase())).filter_map(|m| levels.iter().position(|l| *l == m.level).map(|at| (m, at))).collect();
    // The highest first, then by the group's name, so the role chosen doesn't depend on the order they're read in.
    matched.sort_by(|(a, x), (b, y)| y.cmp(x).then_with(|| a.group.cmp(&b.group)));
    let level = matched.first().map(|(_, at)| *at).unwrap_or(0);
    let compartments: BTreeSet<String> = matched.iter().flat_map(|(m, _)| m.compartments.iter().cloned()).collect();
    let role = matched.iter().find_map(|(m, _)| m.role.clone());
    (level, compartments.into_iter().collect(), role)
}

/// How a person's clearance moved when their groups were applied.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Synced {
    pub lowered: bool,
    pub raised: bool,
    /// Kept as they were, since lowering them would leave nobody who may manage Sepia.
    pub kept_last_manager: bool,
}

/// Whether anyone else, active and a person, may manage Sepia: cleared for its top level and every compartment.
fn another_manager(engine: &mut Engine<'_>, id: &str) -> Result<bool, postgres::Error> {
    let ontology = &engine.compiled.ontology;
    let top = ontology.levels.last().cloned().unwrap_or_default();
    let every: Vec<String> = ontology.compartments.clone();
    Ok(engine
        .client
        .query_opt(
            "SELECT 1 FROM sepia.actors WHERE kind = 'person' AND disabled_at IS NULL AND id <> $1 AND level = $2 AND (model_limit IS NULL OR model_limit = $2) AND compartments @> $3::text[]",
            &[&id, &top, &every],
        )?
        .is_some())
}

/// Whether this person may manage Sepia now.
fn manages_now(engine: &mut Engine<'_>, id: &str) -> bool {
    actors::current(&mut engine.client, &engine.compiled.ontology, id).is_ok_and(|a| may_manage(engine, &a))
}

/// Whether ending or lowering this person would leave nobody who may manage Sepia.
pub fn is_last_manager(engine: &mut Engine<'_>, id: &str) -> Result<bool, String> {
    Ok(manages_now(engine, id) && !another_manager(engine, id).map_err(store_failed)?)
}

/// Applies a person's groups to their clearance and role, if groups decide it: some group is mapped, and the provider
/// keeps this person. A person lowered has their live-update streams ended, so each page reconnects at the new
/// clearance. The last person who may manage is never lowered.
pub fn sync_person(engine: &mut Engine<'_>, id: &str) -> Result<Synced, String> {
    let mappings = mappings(&mut engine.client).map_err(store_failed)?;
    if mappings.is_empty() || !kept_by_provider(&mut engine.client, id).map_err(store_failed)? {
        return Ok(Synced::default());
    }
    let groups = groups_of(&mut engine.client, id).map_err(store_failed)?;
    let levels = engine.compiled.ontology.levels.clone();
    let (level, compartments, role) = ceiling(&levels, &mappings, &groups);
    let Some(row) = engine.client.query_opt("SELECT level, compartments, role FROM sepia.actors WHERE id = $1", &[&id]).map_err(store_failed)? else {
        return Ok(Synced::default());
    };
    let (was_level, was_compartments, was_role): (String, Vec<String>, Option<String>) = (row.get(0), row.get(1), row.get(2));
    let was_at = levels.iter().position(|l| *l == was_level).unwrap_or(0);
    let lowered = level < was_at || was_compartments.iter().any(|c| !compartments.contains(c));
    let raised = level > was_at || compartments.iter().any(|c| !was_compartments.contains(c));
    if !lowered && !raised && was_role == role {
        return Ok(Synced::default());
    }
    if lowered && is_last_manager(engine, id)? {
        return Ok(Synced { kept_last_manager: true, ..Synced::default() });
    }
    // A role that's gone isn't given.
    let role = match role {
        Some(r) if engine.client.query_opt("SELECT 1 FROM sepia.roles WHERE id = $1", &[&r]).map_err(store_failed)?.is_some() => Some(r),
        _ => None,
    };
    engine
        .client
        .execute("UPDATE sepia.actors SET level = $2, compartments = $3, role = $4 WHERE id = $1", &[&id, &levels[level], &compartments, &role])
        .map_err(store_failed)?;
    if lowered {
        end_streams(engine, id);
    }
    Ok(Synced { lowered, raised, kept_last_manager: false })
}

/// Why a manager can't give a person this clearance, if it's above what their groups map to and groups decide it.
pub fn above_groups(engine: &mut Engine<'_>, id: &str, level: Option<&str>, compartments: Option<&[String]>) -> Result<Option<String>, String> {
    let mappings = mappings(&mut engine.client).map_err(store_failed)?;
    if mappings.is_empty() || !kept_by_provider(&mut engine.client, id).map_err(store_failed)? {
        return Ok(None);
    }
    let groups = groups_of(&mut engine.client, id).map_err(store_failed)?;
    let levels = engine.compiled.ontology.levels.clone();
    let (most, allowed, _) = ceiling(&levels, &mappings, &groups);
    let too_high = level.and_then(|l| levels.iter().position(|x| x == l)).is_some_and(|at| at > most);
    let too_wide = compartments.is_some_and(|c| c.iter().any(|c| !allowed.contains(c)));
    Ok((too_high || too_wide).then(|| {
        format!(
            "`{id}`'s groups at the identity provider decide their clearance, and give at most {}{}. Map another of their groups in Access, Directory, or add them to one at the provider.",
            levels[most],
            if allowed.is_empty() { String::new() } else { format!(" with {}", allowed.join(", ")) }
        )
    }))
}

/// Applies every kept person's groups again, after a mapping changed. Says how many were lowered and raised.
pub fn sync_everyone(engine: &mut Engine<'_>) -> Result<(usize, usize), String> {
    let ids: Vec<String> = engine
        .client
        .query(
            "SELECT id FROM sepia.actors a WHERE kind = 'person' AND disabled_at IS NULL
               AND (EXISTS (SELECT 1 FROM sepia.directory_people p WHERE p.actor_id = a.id) OR EXISTS (SELECT 1 FROM sepia.sign_in_groups s WHERE s.actor_id = a.id))
             ORDER BY id",
            &[],
        )
        .map_err(store_failed)?
        .iter()
        .map(|r| r.get(0))
        .collect();
    let (mut lowered, mut raised) = (0, 0);
    for id in ids {
        let synced = sync_person(engine, &id)?;
        lowered += usize::from(synced.lowered);
        raised += usize::from(synced.raised);
    }
    Ok((lowered, raised))
}

/// Ends a person's live-update streams, here and on every other server.
fn end_streams(engine: &mut Engine<'_>, id: &str) {
    if let Some(hub) = engine.events.clone() {
        hub.end_person(id);
    }
    if let Err(e) = sepia_schema::events::notify_revoked(&mut engine.client, id) {
        eprintln!("sepia: other servers couldn't be told to end a person's live updates, so theirs end at the next check: {e}");
    }
}

/// Ends everything a person signs in with, at once: their browser sign-ins, their token, and their live-update streams
/// on every server. `disable` also disables the account, as deactivating it over SCIM does.
pub fn end_access(engine: &mut Engine<'_>, id: &str, disable: bool) -> Result<(), String> {
    let mut txn = engine.client.transaction().map_err(store_failed)?;
    if disable {
        txn.execute("UPDATE sepia.actors SET disabled_at = COALESCE(disabled_at, now()) WHERE id = $1", &[&id]).map_err(store_failed)?;
    }
    actors::revoke_in(&mut txn, id).map_err(store_failed)?;
    sepia_schema::events::notify_revoked(&mut txn, id).map_err(store_failed)?;
    txn.commit().map_err(store_failed)?;
    if let Some(hub) = engine.events.clone() {
        hub.end_person(id);
    }
    // A disabled person's mailbox is suspended at once, and their app passwords stop.
    if disable {
        crate::managed::mail::person_changed(engine, &crate::managed::mail::sepia());
    }
    Ok(())
}

/// At a sign-in with the identity provider: keeps the groups its token named, if it named any, and applies them. A
/// group lost since the last sign-in ends the person's other sign-ins, their token and their streams before this
/// sign-in starts, and lowers them. Says whether a group was lost.
pub fn signed_in_with_groups(engine: &mut Engine<'_>, id: &str, groups: Option<Vec<String>>) -> Result<bool, String> {
    let Some(groups) = groups else { return Ok(false) };
    let now: BTreeSet<String> = groups.iter().map(|g| g.trim().to_lowercase()).filter(|g| !g.is_empty()).collect();
    let before = groups_of(&mut engine.client, id).map_err(store_failed)?;
    let had: Option<Vec<String>> =
        engine.client.query_opt("SELECT groups FROM sepia.sign_in_groups WHERE actor_id = $1", &[&id]).map_err(store_failed)?.map(|r| r.get(0));
    let kept: Vec<String> = now.iter().cloned().collect();
    engine
        .client
        .execute(
            "INSERT INTO sepia.sign_in_groups (actor_id, groups) VALUES ($1, $2) ON CONFLICT (actor_id) DO UPDATE SET groups = EXCLUDED.groups, seen_at = now()",
            &[&id, &kept],
        )
        .map_err(store_failed)?;
    let after = groups_of(&mut engine.client, id).map_err(store_failed)?;
    let lost = had.is_some() && before.iter().any(|g| !after.contains(g));
    let mapped = !mappings(&mut engine.client).map_err(store_failed)?.is_empty();
    if lost && mapped && !is_last_manager(engine, id)? {
        end_access(engine, id, false)?;
    }
    sync_person(engine, id)?;
    Ok(lost)
}

// The SCIM token

/// Whether a token is the SCIM token: its variable's, which wins, or the one sealed here. Compared in constant time.
pub fn is_scim_token(client: &mut postgres::Client, given: &str) -> bool {
    let Some(expected) = keys::secret(client, SCIM_SLOT, SCIM_USE) else { return false };
    if expected.chars().count() < SHORTEST_TOKEN {
        return false;
    }
    expected.len() == given.len() && expected.bytes().zip(given.bytes()).fold(0u8, |diff, (a, b)| diff | (a ^ b)) == 0
}

fn new_scim_token() -> Result<String, String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|_| "A token couldn't be made just now. Try again.".to_string())?;
    Ok(format!("scim_{}", bytes.iter().map(|b| format!("{b:02x}")).collect::<String>()))
}

/// Where the SCIM token comes from, and when it was made, never what it is.
fn token_state(client: &mut postgres::Client) -> Value {
    let from = keys::given(client, SCIM_SLOT, SCIM_USE);
    let made = client
        .query_opt("SELECT given_by, given_at::text FROM sepia.sealed_keys WHERE slot = $1 AND used_by = $2", &[&SCIM_SLOT, &SCIM_USE])
        .ok()
        .flatten()
        .filter(|_| from == Some("sealed"))
        .map(|r| json!({ "by": r.get::<_, String>(0), "at": r.get::<_, String>(1) }));
    json!({ "from": from, "made": made, "variable": SCIM_SLOT })
}

// Access in Settings

/// Only a person who may manage, as themselves, reads or changes Access's directory, with the ask on the record first.
fn allowed(engine: &mut Engine<'_>, actor: &Actor, what: &str, args: &Value, outcome: &str) -> Result<(), Value> {
    if !may_manage(engine, actor) || actor.kind != "person" || actor.via.is_some() {
        engine.log_helper(actor, &format!("access.{what}"), args, "refused");
        return Err(no("not_a_manager", "The directory is for people who may manage Sepia.", "Ask someone who may manage to change it."));
    }
    if !engine.log_helper(actor, &format!("access.{what}"), args, outcome) {
        return Err(no("failed", "This couldn't be put on the record, so it wasn't done.", "Try again in a minute."));
    }
    Ok(())
}

/// `GET /api/access`: the SCIM token's state, the groups the provider keeps and who's in each, and each group's
/// mapping. Never the token.
pub fn read(engine: &mut Engine<'_>, actor: &Actor) -> Value {
    if let Err(refused) = allowed(engine, actor, "read", &json!({}), "ok") {
        return refused;
    }
    let groups = engine.client.query(
        "SELECT g.id, g.display_name, g.idp_id, (SELECT count(*) FROM sepia.directory_members m WHERE m.group_id = g.id) FROM sepia.directory_groups g ORDER BY lower(g.display_name)",
        &[],
    );
    let people = engine.client.query("SELECT count(*) FROM sepia.directory_people", &[]);
    let (Ok(groups), Ok(people), Ok(mapped)) = (groups, people, mappings(&mut engine.client)) else {
        return no("failed", "Access couldn't be read, because Sepia couldn't reach its store.", "Try again in a minute.");
    };
    let ontology = &engine.compiled.ontology;
    json!({
        "scim": token_state(&mut engine.client),
        "sealing": sealed::Key::is_set(),
        "how_to_seal": sealed::HOW_TO_SET,
        "people": people[0].get::<_, i64>(0),
        "groups": groups.iter().map(|r| json!({ "id": r.get::<_, String>(0), "name": r.get::<_, String>(1), "idp_id": r.get::<_, Option<String>>(2), "members": r.get::<_, i64>(3) })).collect::<Vec<_>>(),
        "mappings": mapped.iter().map(|m| json!({ "group": m.group, "role": m.role, "level": m.level, "compartments": m.compartments })).collect::<Vec<_>>(),
        "levels": ontology.levels,
        "compartments": ontology.compartments,
    })
}

/// `POST /api/access`. `do` says which: `rotate_scim_token` makes a new token and gives it back this once,
/// `remove_scim_token` stops SCIM, `map_group` maps a group to a role and ceiling, and `unmap_group` takes a mapping
/// away. A mapping changed applies to everyone the provider keeps at once.
pub fn change(engine: &mut Engine<'_>, actor: &Actor, body: &Value) -> Value {
    let what = body["do"].as_str().unwrap_or_default().to_string();
    // The record has what was asked, and never a token.
    let recorded = json!({ "do": what, "group": body["group"], "role": body["role"], "level": body["level"], "compartments": body["compartments"] });
    if let Err(refused) = allowed(engine, actor, &what, &recorded, "asked") {
        return refused;
    }
    let done = match what.as_str() {
        "rotate_scim_token" => rotate(engine, actor),
        "remove_scim_token" => keys::forget(&mut engine.client, &[SCIM_SLOT])
            .map(|_| json!({ "removed": true, "message": "SCIM is stopped: the token is deleted." }))
            .map_err(|why| no("failed", why, "Try again in a minute.")),
        "map_group" => map_group(engine, actor, body),
        "unmap_group" => unmap_group(engine, body),
        _ => Err(no("bad_change", "That isn't a change Access makes here.", "Use rotate_scim_token, remove_scim_token, map_group or unmap_group.")),
    };
    let outcome = if done.is_ok() { "ok" } else { "refused" };
    engine.log_helper(actor, &format!("access.{what}"), &recorded, outcome);
    done.unwrap_or_else(|refused| refused)
}

fn rotate(engine: &mut Engine<'_>, actor: &Actor) -> Result<Value, Value> {
    if keys::value(SCIM_SLOT).is_some() {
        return Err(no("set_where_sepia_runs", format!("{SCIM_SLOT} is set where Sepia runs, and wins over a token made here."), format!("Change {SCIM_SLOT} where Sepia runs, or unset it to make one here.")));
    }
    if let Err(why) = sealed::Key::from_env() {
        return Err(no("no_secrets_key", why.message(), sealed::HOW_TO_SET));
    }
    let token = new_scim_token().map_err(|why| no("failed", why, "Try again."))?;
    keys::seal(&mut engine.client, SCIM_SLOT, SCIM_USE, &token, &actor.id).map_err(|why| no("not_sealed", why, sealed::HOW_TO_SET))?;
    Ok(json!({ "token": token, "message": "Copy it now: it isn't shown again. The token it replaces stops working at once." }))
}

fn map_group(engine: &mut Engine<'_>, actor: &Actor, body: &Value) -> Result<Value, Value> {
    let group = body["group"].as_str().map(str::trim).unwrap_or_default().to_string();
    if group.is_empty() || group.len() > 256 || group.chars().any(char::is_control) {
        return Err(no("bad_group", "Give the group's name or id, as your identity provider has it.", "Such as Finance, or the group's object id in Entra."));
    }
    let ontology = &engine.compiled.ontology;
    let level = body["level"].as_str().unwrap_or_default().to_string();
    if !ontology.levels.contains(&level) {
        return Err(no("bad_level", format!("Pick a level: {}.", ontology.levels.join(", ")), "Choose the most its members may be cleared for."));
    }
    let compartments: Vec<String> = body["compartments"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
    if let Some(unknown) = compartments.iter().find(|c| !ontology.compartments.contains(c)) {
        return Err(no("bad_compartment", format!("`{unknown}` isn't a compartment. The compartments are {}.", ontology.compartments.join(", ")), "Pick from the list."));
    }
    let role = body["role"].as_str().map(str::trim).filter(|r| !r.is_empty()).map(str::to_string);
    if let Some(role) = &role
        && engine.client.query_opt("SELECT 1 FROM sepia.roles WHERE id = $1", &[role]).map_err(|e| no("failed", store_failed(e), "Try again in a minute."))?.is_none()
    {
        return Err(no("bad_role", format!("There's no role called `{role}`."), "Add it under Roles first, or leave the role empty."));
    }
    engine
        .client
        .execute(
            "INSERT INTO sepia.group_mappings (group_name, role, level, compartments, made_by) VALUES ($1, $2, $3, $4, $5)
             ON CONFLICT (group_name) DO UPDATE SET role = EXCLUDED.role, level = EXCLUDED.level, compartments = EXCLUDED.compartments, made_by = EXCLUDED.made_by, made_at = now()",
            &[&group, &role, &level, &compartments, &actor.id],
        )
        .map_err(|e| no("failed", store_failed(e), "Try again in a minute."))?;
    let (lowered, raised) = sync_everyone(engine).map_err(|why| no("failed", why, "Try again in a minute."))?;
    Ok(json!({ "mapped": group, "lowered": lowered, "raised": raised }))
}

fn unmap_group(engine: &mut Engine<'_>, body: &Value) -> Result<Value, Value> {
    let group = body["group"].as_str().map(str::trim).unwrap_or_default().to_string();
    let removed = engine.client.execute("DELETE FROM sepia.group_mappings WHERE group_name = $1", &[&group]).map_err(|e| no("failed", store_failed(e), "Try again in a minute."))?;
    if removed == 0 {
        return Err(no("not_found", format!("No group called `{group}` is mapped."), "Check the list of mapped groups."));
    }
    let (lowered, raised) = sync_everyone(engine).map_err(|why| no("failed", why, "Try again in a minute."))?;
    Ok(json!({ "unmapped": group, "lowered": lowered, "raised": raised }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(group: &str, level: &str, compartments: &[&str], role: Option<&str>) -> Mapping {
        Mapping { group: group.to_string(), role: role.map(str::to_string), level: level.to_string(), compartments: compartments.iter().map(|c| c.to_string()).collect() }
    }

    #[test]
    fn groups_give_their_highest_level_and_every_compartment_and_an_unmapped_one_gives_nothing() {
        let levels: Vec<String> = ["public", "internal", "confidential"].iter().map(|l| l.to_string()).collect();
        let mappings = vec![m("Finance", "confidential", &["finance"], Some("clerk")), m("Staff", "internal", &[], Some("staff")), m("Hr", "internal", &["hr"], None)];
        let groups = |names: &[&str]| names.iter().map(|n| n.to_lowercase()).collect::<BTreeSet<_>>();
        assert_eq!(ceiling(&levels, &mappings, &groups(&["finance", "staff"])), (2, vec!["finance".to_string()], Some("clerk".to_string())));
        assert_eq!(ceiling(&levels, &mappings, &groups(&["Staff", "HR"])), (1, vec!["hr".to_string()], Some("staff".to_string())));
        assert_eq!(ceiling(&levels, &mappings, &groups(&["Sales", "Everyone"])), (0, Vec::new(), None));
        assert_eq!(ceiling(&levels, &mappings, &groups(&[])), (0, Vec::new(), None));
    }
}
