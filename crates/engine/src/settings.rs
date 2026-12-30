//! Settings: who can sign in and what each is cleared for, teams, and the models Sepia may use and for what. Only
//! someone who may manage, cleared for everything in the model, sees or changes them, and every look and change is on
//! the record. A key for a model is never typed in here: Sepia only keeps the name of the variable that holds it.
//!
//! A role decides which of the six spaces a person's rail shows. It's navigation, not security: the guard decides
//! every read by the person's clearance alone, so a space left off someone's rail still shows them only what they may
//! read if they open its address.

use crate::actors::{self, Actor};
use crate::engine::Engine;
use crate::manager::may_manage;
use sepia_search::local;
use serde_json::{Value, json};

/// The four spaces, in the rail's order. A role names the ones its people see, and Home is always one of them.
const SPACES: &[&str] = &["home", "decisions", "explore", "build"];

/// Spaces taken out of the app. A role saved with one still names it, so it's left out quietly
/// rather than refused, whether it's read or given back.
const RETIRED: &[&str] = &["investigate", "analyse"];

/// Which spaces a person's rail shows, and their role if they have one. Without a role, a person sees every space but
/// Build, and Build too if they may manage, since that's where Sepia is run. This only says what the rail shows: it
/// opens nothing and hides nothing from the guard.
///
/// If the store can't be read, it says so rather than guess at a rail, and `/api/me` answers that the store is
/// unavailable.
pub fn spaces(engine: &mut Engine<'_>, actor: &Actor) -> Result<Value, postgres::Error> {
    let role = engine
        .client
        .query_opt("SELECT r.id, r.name, r.spaces FROM sepia.actors a JOIN sepia.roles r ON r.id = a.role WHERE a.id = $1", &[&actor.id])?;
    Ok(match role {
        Some(row) => {
            let named: Vec<String> = row.get(2);
            let shown: Vec<&str> = SPACES.iter().copied().filter(|s| *s == "home" || named.iter().any(|n| n == s)).collect();
            json!({ "role": { "id": row.get::<_, String>(0), "name": row.get::<_, String>(1) }, "spaces": shown })
        }
        None => {
            let manages = may_manage(engine, actor);
            let shown: Vec<&str> = SPACES.iter().copied().filter(|s| *s != "build" || manages).collect();
            json!({ "role": null, "spaces": shown })
        }
    })
}

/// The longest a role's name may be.
const LONGEST_ROLE_NAME: usize = 64;

/// A role's spaces as given, checked, in the rail's order, with Home always among them.
fn role_spaces(value: &Value) -> Result<Vec<String>, String> {
    let Some(given) = value.as_array() else {
        return Err(format!("Give a role's spaces as a list, such as [\"decisions\", \"explore\"]. The spaces are {}.", SPACES.join(", ")));
    };
    let mut named = Vec::new();
    for space in given {
        match space.as_str() {
            Some(s) if SPACES.contains(&s) => named.push(s),
            Some(s) if RETIRED.contains(&s) => {}
            _ => return Err(format!("`{}` isn't a space. The spaces are {}.", space.as_str().map(str::to_string).unwrap_or_else(|| space.to_string()), SPACES.join(", "))),
        }
    }
    Ok(SPACES.iter().filter(|s| **s == "home" || named.contains(s)).map(|s| s.to_string()).collect())
}

/// A role's name as given, trimmed, if there is one, and no longer than a name should be.
fn role_name(value: &Value) -> Result<Option<String>, String> {
    let name = value.as_str().map(str::trim).filter(|n| !n.is_empty());
    match name {
        Some(n) if n.chars().count() > LONGEST_ROLE_NAME => Err(format!("A role's name is at most {LONGEST_ROLE_NAME} characters. Give it a shorter one.")),
        _ => Ok(name.map(str::to_string)),
    }
}

/// What someone added in a role may read, if it's given: a level and compartments of the model's.
fn role_reads(engine: &Engine<'_>, body: &Value) -> Result<(Option<String>, Option<Vec<String>>), String> {
    let ontology = &engine.compiled.ontology;
    let level = body["level"].as_str().filter(|l| !l.is_empty()).map(str::to_string);
    if level.as_ref().is_some_and(|l| !ontology.levels.contains(l)) {
        return Err(format!("The levels are {}.", ontology.levels.join(", ")));
    }
    let compartments = body.get("compartments").map(strings);
    if let Some(unknown) = compartments.iter().flatten().find(|c| !ontology.compartments.contains(c)) {
        return Err(format!("`{unknown}` isn't a compartment. The compartments are {}.", ontology.compartments.join(", ")));
    }
    Ok((level, compartments))
}

/// The id something new gets: the one given, or one made from its name that nothing in the table has.
fn id_or_new(engine: &mut Engine<'_>, id: &str, name: &Value, table: &str) -> Result<String, String> {
    let name = name.as_str().map(str::trim).unwrap_or_default();
    if !id.is_empty() || name.is_empty() {
        return Ok(id.to_string());
    }
    let taken: Vec<String> = engine.client.query(&format!("SELECT id FROM sepia.{table}"), &[]).map_err(store_failed)?.iter().map(|r| r.get(0)).collect();
    Ok(crate::setup::name_from(name, &|n| taken.iter().any(|t| t == n)))
}

/// What the manager is told when the store fails partway through a change: plain words, and nothing it said, since a
/// store's error can quote a value.
fn store_failed(_: postgres::Error) -> String {
    store_failed_text()
}

fn store_failed_text() -> String {
    "Sepia couldn't reach its store, so nothing was changed. Try again in a minute. If it goes on, whoever runs Sepia should check the store is running.".to_string()
}

fn refused(code: &str, message: impl Into<String>) -> Value {
    json!({ "error": code, "message": message.into() })
}

/// Puts a look or a change on the record. A password is never written there.
fn audit(engine: &mut Engine<'_>, actor: &Actor, what: &str, args: &Value, outcome: &str) -> bool {
    let mut args = args.clone();
    if let Some(map) = args.as_object_mut() {
        map.remove("password");
    }
    // A logo is kept in the firm's profile, and only its size is on the record.
    if let Some(logo) = args.pointer_mut("/firm/logo_base64")
        && let Some(text) = logo.as_str()
    {
        *logo = json!(format!("{} characters", text.len()));
    }
    engine.log_helper(actor, &format!("settings.{what}"), &args, outcome)
}

/// Whether the actor may see or change settings, with the ask on the record first, so nothing is done that the record
/// doesn't hold. A look is on the record as `ok` once it's allowed. A change is on the record as `asked` here, and
/// [`change`] adds how it went once it's been tried.
fn allowed(engine: &mut Engine<'_>, actor: &Actor, what: &str, args: &Value, outcome: &str) -> Result<(), Value> {
    if !may_manage(engine, actor) {
        audit(engine, actor, what, args, "refused");
        return Err(refused("not_a_manager", "Settings are for people cleared for everything in the model."));
    }
    if !audit(engine, actor, what, args, outcome) {
        return Err(refused("failed", "This couldn't be put on the record, so it wasn't done."));
    }
    Ok(())
}

/// Everything settings show: the people and other accounts, the teams, and the models and what each does.
pub fn read(engine: &mut Engine<'_>, actor: &Actor) -> Value {
    if let Err(no) = allowed(engine, actor, "read", &json!({}), "ok") {
        return no;
    }
    let accounts = engine.client.query(
        "SELECT a.id, a.kind, a.level, a.compartments, a.disabled_at IS NOT NULL, a.password_hash IS NOT NULL, a.works_for,
                COALESCE((SELECT array_agg(m.team_id ORDER BY m.team_id) FROM sepia.team_members m WHERE m.person = a.id), '{}'),
                a.role
         FROM sepia.actors a ORDER BY a.kind <> 'person', a.id",
        &[],
    );
    let roles = engine.client.query(
        "SELECT r.id, r.name, r.spaces, COALESCE((SELECT array_agg(a.id ORDER BY a.id) FROM sepia.actors a WHERE a.role = r.id), '{}'), r.level, r.compartments
         FROM sepia.roles r ORDER BY r.name, r.id",
        &[],
    );
    let teams = engine.client.query(
        "SELECT t.id, t.name, COALESCE((SELECT array_agg(m.person ORDER BY m.person) FROM sepia.team_members m WHERE m.team_id = t.id), '{}') FROM sepia.teams t ORDER BY t.id",
        &[],
    );
    let (Ok(accounts), Ok(teams), Ok(roles)) = (accounts, teams, roles) else {
        return refused("failed", "Settings couldn't be read, because Sepia couldn't reach its store. Try again in a minute.");
    };
    // Each person's name as people read it, if they have one.
    let names = crate::people::every_name(&mut engine.client);
    let ai = sepia_gateway::list(&mut engine.client).unwrap_or_else(|_| json!({ "endpoints": [] }));
    let jobs = engine.client.query("SELECT job, endpoint FROM sepia.ai_jobs ORDER BY job", &[]).unwrap_or_default();
    json!({
        "levels": engine.compiled.ontology.levels,
        "compartments": engine.compiled.ontology.compartments,
        "accounts": accounts.iter().map(|r| json!({
            "id": r.get::<_, String>(0),
            "name": names.get(&r.get::<_, String>(0)),
            "kind": r.get::<_, String>(1),
            "level": r.get::<_, String>(2),
            "compartments": r.get::<_, Vec<String>>(3),
            "disabled": r.get::<_, bool>(4),
            "has_password": r.get::<_, bool>(5),
            "works_for": r.get::<_, Option<String>>(6),
            "teams": r.get::<_, Vec<String>>(7),
            "role": r.get::<_, Option<String>>(8),
        })).collect::<Vec<_>>(),
        "spaces": SPACES,
        "roles": roles.iter().map(|r| json!({
            "id": r.get::<_, String>(0),
            "name": r.get::<_, String>(1),
            "spaces": r.get::<_, Vec<String>>(2).into_iter().filter(|s| SPACES.contains(&s.as_str())).collect::<Vec<_>>(),
            "people": r.get::<_, Vec<String>>(3),
            "level": r.get::<_, Option<String>>(4),
            "compartments": r.get::<_, Option<Vec<String>>>(5).unwrap_or_default(),
        })).collect::<Vec<_>>(),
        "teams": teams.iter().map(|r| json!({ "id": r.get::<_, String>(0), "name": r.get::<_, String>(1), "members": r.get::<_, Vec<String>>(2) })).collect::<Vec<_>>(),
        "endpoints": ai["endpoints"],
        "jobs": jobs.iter().map(|r| json!({ "job": r.get::<_, String>(0), "endpoint": r.get::<_, String>(1) })).collect::<Vec<_>>(),
        "sign_in": crate::oidc::config(&mut engine.client).map(|c| {
            let secret_is_set = c.secret_env.as_deref().map(|n| sepia_gateway::keys::given(&mut engine.client, n, &crate::oidc::sign_in_use(&c.issuer)).is_some());
            json!({
                "name": c.name, "issuer": c.issuer, "client_id": c.client_id, "claim": c.claim, "redirect": c.redirect,
                "provider": c.provider, "secret_env": c.secret_env, "secret_is_set": secret_is_set,
            })
        }),
        "external_ids": engine.client.query("SELECT id, external_id FROM sepia.actors WHERE external_id IS NOT NULL", &[]).unwrap_or_default()
            .iter().map(|r| (r.get::<_, String>(0), json!(r.get::<_, String>(1)))).collect::<serde_json::Map<_, _>>(),
        "routing": routing(engine),
        "spend": crate::spend::read(&mut engine.client),
        "firm": crate::firm::read(&mut engine.client),
    })
}

/// Every flag rule in the model, with who gets its work and how long they have, if anyone's been named.
fn routing(engine: &mut Engine<'_>) -> Value {
    let set: Vec<(String, String, String, Option<i32>)> = engine
        .client
        .query("SELECT rule, owner_kind, owner, due_days FROM sepia.work_routing", &[])
        .unwrap_or_default()
        .iter()
        .map(|r| (r.get(0), r.get(1), r.get(2), r.get(3)))
        .collect();
    let mut out = Vec::new();
    for (ty, t) in &engine.compiled.ontology.object_types {
        for (name, rule) in t.rules.iter().filter(|(_, r)| r.kind == "flag" || r.kind == "threshold") {
            let key = format!("{ty}.{name}");
            let found = set.iter().find(|(r, ..)| *r == key);
            out.push(json!({
                "rule": key,
                "meaning": rule.meaning,
                "severity": rule.severity,
                "owner_kind": found.map(|f| &f.1),
                "owner": found.map(|f| &f.2),
                "due_days": found.and_then(|f| f.3),
            }));
        }
    }
    json!(out)
}

/// Sets who gets a rule's work, and gives them its open work that nobody owns yet.
fn set_routing(engine: &mut Engine<'_>, body: &Value) -> Result<Value, String> {
    let rule = body["rule"].as_str().unwrap_or_default();
    let is_rule = rule.split_once('.').is_some_and(|(ty, name)| {
        engine.compiled.ontology.object_types.get(ty).and_then(|t| t.rules.get(name)).is_some_and(|r| r.kind == "flag" || r.kind == "threshold")
    });
    if !is_rule {
        return Err(format!("There's no flag rule called `{rule}`. Name it as Type.rule."));
    }
    let kind = body["owner_kind"].as_str().unwrap_or_default();
    let owner = body["owner"].as_str().unwrap_or_default();
    let exists = match kind {
        "team" => engine.client.query_opt("SELECT 1 FROM sepia.teams WHERE id = $1", &[&owner]),
        "person" | "agent" => engine.client.query_opt("SELECT 1 FROM sepia.actors WHERE id = $1 AND kind = $2 AND disabled_at IS NULL", &[&owner, &kind]),
        _ => return Err("An owner is a person, a team or an agent.".to_string()),
    }
    .map_err(store_failed)?;
    if exists.is_none() {
        return Err(format!("There's no {kind} called `{owner}`."));
    }
    let due_days = body["due_days"].as_i64().map(|d| d as i32);
    if due_days.is_some_and(|d| !(1..=365).contains(&d)) {
        return Err("Due days are from 1 to 365.".to_string());
    }
    engine
        .client
        .execute(
            "INSERT INTO sepia.work_routing (rule, owner_kind, owner, due_days) VALUES ($1, $2, $3, $4)
             ON CONFLICT (rule) DO UPDATE SET owner_kind = EXCLUDED.owner_kind, owner = EXCLUDED.owner, due_days = EXCLUDED.due_days",
            &[&rule, &kind, &owner, &due_days],
        )
        .map_err(store_failed)?;
    let (ty, name) = rule.split_once('.').unwrap_or_default();
    let given = engine
        .client
        .query(
            "UPDATE sepia.work_items w SET owner_kind = $3, owner = $4,
                    due_at = COALESCE(w.due_at, CASE WHEN $5::int IS NULL THEN NULL ELSE w.created_at + make_interval(days => $5) END)
             FROM sepia.flags f
             WHERE f.id = w.flag_id AND f.object_type = $1 AND f.rule = $2 AND w.owner IS NULL AND w.state IN ('open', 'in_progress', 'waiting')
             RETURNING w.id",
            &[&ty, &name, &kind, &owner, &due_days],
        )
        .map_err(store_failed)?;
    for row in &given {
        let item: i64 = row.get(0);
        let _ = engine.client.execute(
            "INSERT INTO sepia.work_events (item_id, actor, kind, text) VALUES ($1, 'rule', 'assigned', $2)",
            &[&item, &format!("{kind}:{owner}")],
        );
    }
    Ok(json!({ "rule": rule, "owner_kind": kind, "owner": owner, "due_days": due_days, "assigned": given.len() }))
}

fn strings(value: &Value) -> Vec<String> {
    value.as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect()
}

/// Whether this can be a sign-in name.
pub fn is_name(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.chars().next().is_some_and(|c| c.is_ascii_lowercase()) && id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '.' || c == '-')
}

/// One change. `do` says which: add a person, give one a link to choose a password on, change an account (its role too),
/// add, change or remove a role, add or
/// remove a team or a member, add a model, give
/// a job to a model or take it away, test a model, route a rule's work, or set what a model costs and the most that may
/// be spent on them.
///
/// The ask is on the record before it's tried, as `asked`, and how it went after: `ok` if it was done, `refused` if it
/// wasn't, for whatever reason.
pub fn change(engine: &mut Engine<'_>, actor: &Actor, body: &Value) -> Value {
    let what = body["do"].as_str().unwrap_or_default().to_string();
    if let Err(no) = allowed(engine, actor, &what, body, "asked") {
        return no;
    }
    let result = tried(engine, &what, body, actor);
    let outcome = if result.get("error").is_some() { "refused" } else { "ok" };
    // The change is made or refused by now, so a line that can't be written can't undo it. The `asked` line above holds
    // that it was tried.
    audit(engine, actor, &what, body, outcome);
    result
}

fn tried(engine: &mut Engine<'_>, what: &str, body: &Value, actor: &Actor) -> Value {
    let what = what.to_string();
    let ontology = &engine.compiled.ontology;
    let levels = ontology.levels.clone();
    let compartments_known = ontology.compartments.clone();
    let id = body["id"].as_str().unwrap_or_default().trim().to_string();
    let done: Result<Value, String> = match what.as_str() {
        // In a role, they may read what it gives new people, unless a level is given. With neither, the least there is.
        // `invite` gives a link they choose their password on, which is only in this answer.
        "add_person" => (|| {
            let id = id_or_new(engine, &id, &body["name"], "actors")?;
            if !is_name(&id) {
                return Err("A sign-in name is lowercase letters, digits, dots, dashes and underscores, starting with a letter.".to_string());
            }
            let role = body["role"].as_str().map(str::trim).filter(|r| !r.is_empty()).map(str::to_string);
            let no_role = |role: &str| format!("There's no role called `{role}`. Add it under Roles first, or pick one of the roles listed there.");
            // The password is hashed before anything is held, and the person and their password are kept together, so
            // a refused one leaves no account behind.
            // Their name as people read it, such as "Ida Berg", if it's given.
            let full_name = crate::people::cleaned(body["name"].as_str().unwrap_or_default())?;
            let hashed = body["password"].as_str().filter(|p| !p.is_empty()).map(actors::hashed_password).transpose()?;
            let mut txn = engine.client.transaction().map_err(store_failed)?;
            let reads = match &role {
                Some(r) => {
                    let row = txn.query_opt("SELECT level, compartments FROM sepia.roles WHERE id = $1 FOR SHARE", &[r]).map_err(store_failed)?.ok_or_else(|| no_role(r))?;
                    (row.get::<_, Option<String>>(0), row.get::<_, Option<Vec<String>>>(1).unwrap_or_default())
                }
                None => (None, Vec::new()),
            };
            // A level or compartment the model no longer has gives nothing.
            let level = body["level"].as_str().map(str::to_string).or(reads.0.filter(|l| levels.contains(l))).or(levels.first().cloned()).unwrap_or_default();
            let compartments = if body.get("compartments").is_some() { strings(&body["compartments"]) } else { reads.1.into_iter().filter(|c| compartments_known.contains(c)).collect() };
            if let Err(e) = actors::add_in(&mut txn, &engine.compiled.ontology, &id, "person", &level, &compartments, None) {
                return Err(match e.downcast_ref::<postgres::Error>() {
                    Some(pg) if pg.code() == Some(&postgres::error::SqlState::UNIQUE_VIOLATION) => {
                        format!("There's already an account called `{id}`. Pick another sign-in name.")
                    }
                    Some(_) => store_failed_text(),
                    // A level or compartment that isn't the model's, said in plain words already.
                    None => e.to_string(),
                });
            }
            if let Some(hashed) = &hashed {
                actors::keep_password_in(&mut txn, &id, hashed).map_err(store_failed)?;
            }
            crate::people::keep_in(&mut txn, &id, full_name.as_deref()).map_err(store_failed)?;
            if let Some(role) = &role {
                txn.execute("UPDATE sepia.actors SET role = $2 WHERE id = $1", &[&id, role]).map_err(store_failed)?;
            }
            let link = if body["invite"] == true { Some(crate::setup::link_in(&mut txn, &id, &actor.id).map_err(store_failed)?) } else { None };
            txn.commit().map_err(store_failed)?;
            crate::managed::mail::person_changed(engine, actor);
            Ok(match link {
                Some(link) => json!({ "added": id, "link": link, "days": crate::setup::INVITE_DAYS }),
                None => json!({ "added": id }),
            })
        })(),
        // A new link for someone who's here already: they never used theirs, or forgot their password. It ends the last.
        "invite" => (|| {
            let mut txn = engine.client.transaction().map_err(store_failed)?;
            let found = txn.query_opt("SELECT disabled_at IS NOT NULL FROM sepia.actors WHERE id = $1 AND kind = 'person' FOR SHARE", &[&id]).map_err(store_failed)?;
            match found.map(|r| r.get::<_, bool>(0)) {
                None => return Err(format!("There's no person called `{id}`. Check the name in the list of people.")),
                Some(true) => return Err("Their account is disabled, so a link would open nothing. Enable it first.".to_string()),
                Some(false) => {}
            }
            let link = crate::setup::link_in(&mut txn, &id, &actor.id).map_err(store_failed)?;
            txn.commit().map_err(store_failed)?;
            Ok(json!({ "invited": id, "link": link, "days": crate::setup::INVITE_DAYS }))
        })(),
        // Everything asked for is checked first, then written in one transaction, so a change that's refused leaves the
        // account as it was.
        "change_account" => (|| {
            let found = engine.client.query_opt("SELECT kind FROM sepia.actors WHERE id = $1", &[&id]).map_err(store_failed)?;
            let Some(found) = found else {
                return Err(format!("There's no account called `{id}`. Check the name in the list of people and accounts."));
            };
            let kind: String = found.get(0);
            // Nobody changes or locks out their own account here, so a manager can't take away their own access.
            if id == actor.id && (body.get("level").is_some() || body.get("compartments").is_some() || body["disabled"] == true) {
                return Err("You can't change your own clearance or disable yourself. Ask another manager.".to_string());
            }
            let level = body["level"].as_str();
            if let Some(level) = level
                && !levels.iter().any(|l| l == level)
            {
                return Err(format!("The levels are {}.", levels.join(", ")));
            }
            let compartments = body.get("compartments").map(strings);
            if let Some(unknown) = compartments.iter().flatten().find(|c| !compartments_known.contains(c)) {
                return Err(format!("`{unknown}` isn't a compartment. The compartments are {}.", compartments_known.join(", ")));
            }
            // A person whose groups decide their clearance is never raised above what those groups map to.
            if (level.is_some() || compartments.is_some())
                && let Some(why) = crate::directory::above_groups(engine, &id, level, compartments.as_deref())?
            {
                return Err(why);
            }
            let password = body["password"].as_str().filter(|p| !p.is_empty());
            if password.is_some() && kind != "person" {
                return Err("Only a person has a password. Agents and services sign in with their token.".to_string());
            }
            // Their role, which only decides the spaces they see. Empty takes it away. Only people have one.
            let role = body["role"].as_str().map(|r| Some(r.trim().to_string()).filter(|r| !r.is_empty()));
            if role.is_some() && kind != "person" {
                return Err("Only a person has a role. An agent's or a service's reach is set by its clearance.".to_string());
            }
            // Their name as people read it. Only a person has one; empty takes it away.
            let full_name = body.get("name").map(|n| crate::people::cleaned(n.as_str().unwrap_or_default())).transpose()?;
            if full_name.is_some() && kind != "person" {
                return Err("Only a person has a name beside their sign-in name. An agent or a service is known by its id.".to_string());
            }
            // A password is hashed before anything is held, since hashing takes a moment on purpose.
            let hashed = password.map(actors::hashed_password).transpose()?;
            let mut txn = engine.client.transaction().map_err(store_failed)?;
            // The role is held first, before the account, in the same order removing a role takes them, so the two
            // can't wait on each other. While it's held, removing it at the same moment waits, and then takes it from
            // this person too. A role that's gone by now isn't given at all.
            if let Some(Some(role)) = &role
                && txn.query_opt("SELECT 1 FROM sepia.roles WHERE id = $1 FOR SHARE", &[role]).map_err(store_failed)?.is_none()
            {
                return Err(format!("There's no role called `{role}`. Add it under Roles first, or pick one of the roles listed there."));
            }
            if let Some(level) = level {
                txn.execute("UPDATE sepia.actors SET level = $2 WHERE id = $1", &[&id, &level]).map_err(store_failed)?;
            }
            if let Some(compartments) = &compartments {
                txn.execute("UPDATE sepia.actors SET compartments = $2 WHERE id = $1", &[&id, compartments]).map_err(store_failed)?;
            }
            if let Some(disabled) = body["disabled"].as_bool() {
                txn.execute("UPDATE sepia.actors SET disabled_at = CASE WHEN $2 THEN now() ELSE NULL END WHERE id = $1", &[&id, &disabled])
                    .map_err(store_failed)?;
                // A disabled person is signed out everywhere at once, and their AI's tokens end, so none works again if
                // the account is used again. An agent or a service keeps its token for when it's switched back on.
                if disabled && kind == "person" {
                    actors::revoke_in(&mut txn, &id).map_err(|e| e.to_string())?;
                }
            }
            if let Some(hashed) = &hashed {
                actors::keep_password_in(&mut txn, &id, hashed).map_err(store_failed)?;
                // Whoever knew the old one may have made a token with it, so those end too.
                actors::revoke_in(&mut txn, &id).map_err(|e| e.to_string())?;
            }
            if let Some(full_name) = &full_name {
                crate::people::keep_in(&mut txn, &id, full_name.as_deref()).map_err(store_failed)?;
            }
            match &role {
                Some(Some(role)) => {
                    let given = txn
                        .execute("UPDATE sepia.actors SET role = $2 WHERE id = $1 AND EXISTS (SELECT 1 FROM sepia.roles WHERE id = $2)", &[&id, role])
                        .map_err(store_failed)?;
                    if given != 1 {
                        return Err(format!("There's no role called `{role}`. Add it under Roles first, or pick one of the roles listed there."));
                    }
                }
                Some(None) => {
                    txn.execute("UPDATE sepia.actors SET role = NULL WHERE id = $1", &[&id]).map_err(store_failed)?;
                }
                None => {}
            }
            // Who they are at the identity provider, if that isn't their sign-in name here. Empty clears it.
            if let Some(external) = body["external_id"].as_str() {
                let external = Some(external.trim()).filter(|e| !e.is_empty());
                match txn.execute("UPDATE sepia.actors SET external_id = $2 WHERE id = $1", &[&id, &external]) {
                    Ok(_) => {}
                    Err(e) if e.code() == Some(&postgres::error::SqlState::UNIQUE_VIOLATION) => {
                        return Err("Another account already signs in as that. Give each person their own name at the identity provider.".to_string());
                    }
                    Err(e) => return Err(store_failed(e)),
                }
            }
            txn.commit().map_err(store_failed)?;
            // Their mailbox follows at once, when Sepia runs the firm's mail: suspended as they're disabled, and back
            // as they're enabled, or as their role or level changes who reads a shared mailbox.
            crate::managed::mail::person_changed(engine, actor);
            // Their live updates end too, here and on any other server, rather than at the next check.
            if body["disabled"] == true {
                if let Some(hub) = engine.events.clone() {
                    hub.end_person(&id);
                }
                let _ = sepia_schema::events::notify_revoked(&mut engine.client, &id);
            }
            Ok(json!({ "changed": id }))
        })(),
        "add_team" => (|| {
            let id = id_or_new(engine, &id, &body["name"], "teams")?;
            if !is_name(&id) {
                return Err("A team's id is lowercase letters, digits, dots, dashes and underscores, starting with a letter.".to_string());
            }
            let name = body["name"].as_str().map(str::trim).filter(|n| !n.is_empty()).unwrap_or(&id).to_string();
            engine.client.execute("INSERT INTO sepia.teams (id, name) VALUES ($1, $2)", &[&id, &name]).map_err(|e| {
                if e.code() == Some(&postgres::error::SqlState::UNIQUE_VIOLATION) { format!("There's already a team called `{id}`. Give the new one another id.") } else { store_failed(e) }
            })?;
            Ok(json!({ "added": id }))
        })(),
        "add_role" | "change_role" => (|| {
            let id = if what == "add_role" { id_or_new(engine, &id, &body["name"], "roles")? } else { id.clone() };
            if !is_name(&id) {
                return Err("A role's id is lowercase letters, digits, dots, dashes and underscores, starting with a letter.".to_string());
            }
            let name = role_name(&body["name"])?;
            let (level, compartments) = role_reads(engine, body)?;
            if what == "add_role" {
                let spaces = role_spaces(&body["spaces"])?;
                let name = name.unwrap_or_else(|| id.clone());
                let sql = "INSERT INTO sepia.roles (id, name, spaces, level, compartments) VALUES ($1, $2, $3, $4, $5)";
                return match engine.client.execute(sql, &[&id, &name, &spaces, &level, &compartments]) {
                    Ok(_) => Ok(json!({ "added": id, "spaces": spaces })),
                    Err(e) if e.code() == Some(&postgres::error::SqlState::UNIQUE_VIOLATION) => {
                        Err(format!("There's already a role called `{id}`. Give the new one another id, or change that one."))
                    }
                    Err(e) => Err(store_failed(e)),
                };
            }
            // Everything is checked before anything is written.
            let spaces = if body.get("spaces").is_some() { Some(role_spaces(&body["spaces"])?) } else { None };
            let changed = engine
                .client
                .execute(
                    "UPDATE sepia.roles SET name = COALESCE($2, name), spaces = COALESCE($3, spaces), level = COALESCE($4, level), compartments = COALESCE($5, compartments) WHERE id = $1",
                    &[&id, &name, &spaces, &level, &compartments],
                )
                .map_err(store_failed)?;
            if changed == 0 {
                return Err(format!("There's no role called `{id}`. Add it under Roles first, or check its id there."));
            }
            Ok(json!({ "changed": id }))
        })(),
        // Its people keep their accounts and clearance, and see the spaces a person without a role sees. The role goes
        // first, so a person being given it at the same moment is waited for, and then loses it too.
        "remove_role" => (|| {
            let mut txn = engine.client.transaction().map_err(store_failed)?;
            let removed = txn.execute("DELETE FROM sepia.roles WHERE id = $1", &[&id]).map_err(store_failed)?;
            if removed == 0 {
                return Err(format!("There's no role called `{id}`. It may have been removed already: check the list under Roles."));
            }
            txn.execute("UPDATE sepia.actors SET role = NULL WHERE role = $1", &[&id]).map_err(store_failed)?;
            txn.commit().map_err(store_failed)?;
            Ok(json!({ "removed": id }))
        })(),
        "remove_team" => engine.client.execute("DELETE FROM sepia.teams WHERE id = $1", &[&id]).map(|_| json!({ "removed": id })).map_err(store_failed),
        "add_member" | "remove_member" => (|| {
            let person = body["person"].as_str().unwrap_or_default();
            if what == "add_member" {
                let is_person = engine.client.query_opt("SELECT 1 FROM sepia.actors WHERE id = $1 AND kind = 'person'", &[&person]).map_err(store_failed)?.is_some();
                if !is_person {
                    return Err(format!("There's no person called `{person}`."));
                }
                engine.client.execute("INSERT INTO sepia.team_members (team_id, person) VALUES ($1, $2) ON CONFLICT DO NOTHING", &[&id, &person]).map_err(|e| {
                    if e.code() == Some(&postgres::error::SqlState::FOREIGN_KEY_VIOLATION) { format!("There's no team called `{id}`. Add it under Teams first.") } else { store_failed(e) }
                })?;
            } else {
                engine.client.execute("DELETE FROM sepia.team_members WHERE team_id = $1 AND person = $2", &[&id, &person]).map_err(store_failed)?;
            }
            Ok(json!({ "team": id, "person": person }))
        })(),
        "add_endpoint" => (|| {
            let named: Vec<String> = body["compartments"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
            let compartments = sepia_gateway::checked_compartments(&compartments_known, &named)?;
            let new = sepia_gateway::NewEndpoint {
                name: &id,
                url: body["url"].as_str().unwrap_or_default(),
                model: body["model"].as_str().unwrap_or_default(),
                runs: body["runs"].as_str().unwrap_or("external"),
                highest_level: body["highest_level"].as_str().unwrap_or_default(),
                compartments: &compartments,
                key_env: body["key_env"].as_str().filter(|k| !k.is_empty()),
                dimensions: body["dimensions"].as_i64().map(|d| d as i32),
                closest_distance: body["closest"].as_f64(),
            };
            sepia_gateway::add(&mut engine.client, &levels, &new).map(|_| json!({ "added": id }))
        })(),
        // Which compartments an endpoint may receive. A session on it reads with only those its actor holds as well.
        "set_endpoint_compartments" => {
            let named: Vec<String> = body["compartments"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
            sepia_gateway::set_compartments(&mut engine.client, &compartments_known, &id, &named).map(|_| json!({ "endpoint": id, "compartments": named }))
        }
        // The clearance of data a fine-tuned endpoint was trained on: actors below it can't call this endpoint.
        "set_endpoint_trained" => {
            let trained_level = body["trained_level"].as_str().filter(|s| !s.is_empty());
            let named: Vec<String> = body["trained_compartments"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
            sepia_gateway::set_trained_clearance(&mut engine.client, &levels, &compartments_known, &id, trained_level, &named)
                .map(|_| json!({ "endpoint": id, "trained_level": trained_level, "trained_compartments": named }))
        }
        "assign" => {
            let job = body["job"].as_str().unwrap_or_default();
            let for_agents = job == sepia_gateway::AGENTS || job.starts_with("agent:");
            if !(["copilot", "embeddings", "reranking", "scans", "modelling", "documents"].contains(&job) || for_agents) {
                Err("A job is copilot, embeddings, reranking, scans, modelling, documents, agents, or agent:ID.".to_string())
            } else if for_agents
                && matches!(sepia_gateway::load(&mut engine.client, &levels, &id), Ok(Some(e)) if e.trained_level.is_some())
                && !crate::evals::has_passing_eval(engine, &id)
            {
                Err(format!("`{id}` hasn't passed the live model's eval suite yet. Run an eval on `{id}` before agents use it."))
            } else {
                (|| {
                    let mut txn = engine.client.transaction().map_err(store_failed)?;
                    crate::agents::end_rooms_for(&mut txn, job, Some(&id), &actor.id).map_err(store_failed)?;
                    local::assign(&mut txn, job, &id)?;
                    txn.commit().map_err(store_failed)?;
                    Ok(json!({ "job": job, "endpoint": id }))
                })()
            }
        }
        "unassign" => (|| {
            let job = body["job"].as_str().unwrap_or_default();
            let mut txn = engine.client.transaction().map_err(store_failed)?;
            crate::agents::end_rooms_for(&mut txn, job, None, &actor.id).map_err(store_failed)?;
            local::unassign(&mut txn, job)?;
            txn.commit().map_err(store_failed)?;
            Ok(json!({ "unassigned": job }))
        })(),
        // How many passages the reranking model reads for one search.
        "set_reads" => local::set_reads(&mut engine.client, body["reads"].as_u64().unwrap_or_default() as usize).map(|_| json!({ "reads": body["reads"] })),
        "test_endpoint" => match sepia_gateway::load(&mut engine.client, &levels, &id) {
            Ok(Some(endpoint)) => sepia_gateway::test_chat(&mut engine.client, &endpoint).map(|_| json!({ "tested": id, "ok": true })),
            _ => Err(format!("There's no model endpoint called `{id}`.")),
        },
        "set_sign_in" => crate::oidc::set_config(&mut engine.client, &body["sign_in"]),
        "set_routing" => set_routing(engine, body),
        // The firm's own details, which an app's documents show, such as its name, tax number and bank.
        "set_firm" => crate::firm::set(&mut engine.client, &body["firm"]),
        // What each model costs, per million tokens in and out, and the most the firm or one agent may spend in a month.
        "set_price" => crate::spend::set_price(&mut engine.client, &id, body),
        "set_spend_cap" => crate::spend::set_cap(&mut engine.client, body),
        "clear_routing" => engine
            .client
            .execute("DELETE FROM sepia.work_routing WHERE rule = $1", &[&body["rule"].as_str().unwrap_or_default()])
            .map(|n| json!({ "cleared": body["rule"], "found": n > 0 }))
            .map_err(store_failed),
        _ => Err("That isn't a change settings make.".to_string()),
    };
    done.unwrap_or_else(|why| refused("refused", why))
}
