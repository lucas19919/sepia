//! Build's External tools: the tools outside Sepia that read its governed data. A data manager makes a
//! BI connection here, which is a service account at a clearance they pick, reading the governed views over SQL
//! (`wire.rs`). Its password is shown once and only its hash is kept, the same as a token's. Each connection shows when
//! it was last used and how many views it read today, from the audit log, and revoking it stops its next query at once,
//! since the SQL server checks the account again before every read.
//!
//! Each connection says which tool it's for and whose it is, who answers for it: its maker until someone else is named.
//! The AI clients people connected with their own tokens are listed beside them, by person and by the program that uses
//! each, so a data manager sees everything that reads Sepia from outside, and may end any of it.
//!
//! What a connection will see is `governed_preview`, a tool, so it goes through `Engine::call` like every read. Making,
//! listing and revoking are for a data manager signed in as themselves, never with a token, and each is on the audit log,
//! without the password.

use sepia_engine::actors::{self, Actor};
use sepia_engine::engine::Engine;
use sepia_engine::manager::may_manage;
use serde_json::{Value, json};

/// The longest name a connection may have.
const LONGEST_NAME: usize = 80;

/// How long an account's id may be, `bi_` included.
const LONGEST_ID: usize = 40;

/// The tools a BI connection may be for, as the screens name them. `other` is any that speaks PostgreSQL.
const TOOLS: [&str; 6] = ["power_bi", "metabase", "tableau", "excel", "looker", "other"];

fn no(code: &str, message: impl Into<String>, fix: impl Into<String>) -> Value {
    json!({ "error": code, "message": message.into(), "fix": fix.into() })
}

/// Whether this is a data manager signed in as themselves.
fn manager(engine: &Engine<'_>, actor: &Actor) -> bool {
    actor.via.is_none() && may_manage(engine, actor)
}

fn not_a_manager() -> Value {
    no("not_a_manager", "External tools are for whoever looks after the data.", "Ask a data manager to connect the tool.")
}

/// Where a SQL client connects: the host people reach Sepia at, and the SQL server's port, if it's listening.
fn sql_address() -> Value {
    let host = std::env::var(sepia_engine::production::PUBLIC_URL_ENV)
        .ok()
        .and_then(|url| url.trim().split("://").nth(1).map(|rest| rest.split(['/', ':']).next().unwrap_or_default().to_string()))
        .filter(|h| !h.is_empty())
        .unwrap_or_else(|| "localhost".to_string());
    match crate::wire::listening() {
        Some(on) => json!({ "host": host, "port": on.port, "database": "sepia", "tls": on.tls, "listening": true }),
        None => json!({ "host": host, "port": null, "database": "sepia", "tls": false, "listening": false }),
    }
}

/// An account's id from the name a person gave it: `bi_` and its letters and digits, lower case, joined by `_`.
pub fn id_for(name: &str) -> String {
    let mut id = String::from("bi");
    let mut gap = true;
    for c in name.chars().flat_map(char::to_lowercase) {
        if !c.is_ascii_alphanumeric() {
            gap = true;
            continue;
        }
        if id.len() + usize::from(gap) + 1 > LONGEST_ID {
            break;
        }
        if gap {
            id.push('_');
        }
        id.push(c);
        gap = false;
    }
    if id == "bi" {
        id.push_str("_connection");
    }
    id
}

/// The tool and the person a request names, each if it names one, or why it can't be that.
fn told(engine: &mut Engine<'_>, body: &Value) -> Result<(Option<String>, Option<String>), Value> {
    let tool = body["tool"].as_str().map(str::to_string);
    if tool.as_deref().is_some_and(|t| !TOOLS.contains(&t)) {
        return Err(no("bad_tool", "That isn't a tool Sepia knows by name.", format!("Use one of {}.", TOOLS.join(", "))));
    }
    let person = body["person"].as_str().map(str::to_string);
    if let Some(id) = &person {
        let found = engine.client.query_opt("SELECT 1 FROM sepia.actors WHERE id = $1 AND kind = 'person' AND disabled_at IS NULL", &[id]);
        if !found.is_ok_and(|r| r.is_some()) {
            return Err(no("bad_person", "That isn't a person with an account that works.", "Pick someone from the list."));
        }
    }
    Ok((tool, person))
}

/// The BI connections, each by its name, tool, person, clearance, who made it and when, when it was last used and how
/// many views it read today; the AI clients people connected, never a token itself; the people a connection may be
/// given to; and where a SQL client connects.
pub fn read(engine: &mut Engine<'_>, actor: &Actor) -> (u16, Value) {
    if !manager(engine, actor) {
        return (403, not_a_manager());
    }
    let rows = engine
        .client
        .query(
            "SELECT a.id, coalesce(s.name, a.id), a.level, a.compartments, coalesce(s.made_at, a.created_at)::text, s.made_by,
                    (SELECT max(at)::text FROM sepia.audit u WHERE u.actor_id = a.id),
                    (SELECT count(*) FROM sepia.audit u WHERE u.actor_id = a.id AND u.tool = 'view' AND u.at >= date_trunc('day', now())),
                    s.tool, coalesce(s.belongs_to, s.made_by)
             FROM sepia.actors a LEFT JOIN sepia.service_accounts s ON s.actor_id = a.id
             WHERE a.kind = 'service' AND a.disabled_at IS NULL
             ORDER BY coalesce(s.made_at, a.created_at) DESC",
            &[],
        )
        .unwrap_or_default();
    let accounts: Vec<Value> = rows
        .iter()
        .map(|r| {
            json!({
                "id": r.get::<_, String>(0),
                "name": r.get::<_, String>(1),
                "level": r.get::<_, String>(2),
                "compartments": r.get::<_, Vec<String>>(3),
                "made_at": r.get::<_, String>(4),
                "made_by": r.get::<_, Option<String>>(5),
                "used_at": r.get::<_, Option<String>>(6),
                "reads_today": r.get::<_, i64>(7),
                "tool": r.get::<_, Option<String>>(8),
                "person": r.get::<_, Option<String>>(9),
            })
        })
        .collect();
    let rows = engine
        .client
        .query(
            "SELECT t.id, t.name, t.client, t.actor_id, a.level, a.compartments, t.made_at::text, t.used_at::text, t.last_four
             FROM sepia.ai_tokens t JOIN sepia.actors a ON a.id = t.actor_id
             WHERE t.revoked_at IS NULL AND a.disabled_at IS NULL ORDER BY t.made_at DESC",
            &[],
        )
        .unwrap_or_default();
    let tokens: Vec<Value> = rows
        .iter()
        .map(|r| {
            json!({
                "id": r.get::<_, i64>(0),
                "name": r.get::<_, String>(1),
                "client": r.get::<_, Option<String>>(2),
                "person": r.get::<_, String>(3),
                "level": r.get::<_, String>(4),
                "compartments": r.get::<_, Vec<String>>(5),
                "made_at": r.get::<_, String>(6),
                "used_at": r.get::<_, Option<String>>(7),
                "last_four": r.get::<_, String>(8),
            })
        })
        .collect();
    let people: Vec<String> = engine
        .client
        .query("SELECT id FROM sepia.actors WHERE kind = 'person' AND disabled_at IS NULL ORDER BY id", &[])
        .map(|rows| rows.iter().map(|r| r.get(0)).collect())
        .unwrap_or_default();
    let ontology = &engine.compiled.ontology;
    (200, json!({ "accounts": accounts, "tokens": tokens, "people": people, "sql": sql_address(), "levels": ontology.levels, "compartments": ontology.compartments }))
}

/// Makes a BI connection: a service account named by `name`, at `level` and `compartments`, for a `tool` and a `person`
/// who answers for it, the maker if none is named. Its password is given back this once.
pub fn make(engine: &mut Engine<'_>, actor: &Actor, body: &Value) -> (u16, Value) {
    if !manager(engine, actor) {
        return (403, not_a_manager());
    }
    let name = body["name"].as_str().map(str::trim).unwrap_or_default().to_string();
    if name.is_empty() || name.chars().count() > LONGEST_NAME || name.chars().any(char::is_control) {
        return (400, no("bad_name", "Name the connection for the tool that will use it.", format!("Use a name of up to {LONGEST_NAME} characters, such as Power BI, finance.")));
    }
    let Some(level) = body["level"].as_str().map(str::to_string) else {
        return (400, no("bad_level", "Pick the clearance it reads at.", format!("The levels are {}.", engine.compiled.ontology.levels.join(", "))));
    };
    let compartments: Vec<String> = body["compartments"].as_array().map(|c| c.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default();
    let (tool, person) = match told(engine, body) {
        Ok(told) => told,
        Err(why) => return (400, why),
    };
    let person = person.unwrap_or_else(|| actor.id.clone());
    // A free id: the name's, or with a number after it if that's taken.
    let base = id_for(&name);
    let mut id = base.clone();
    for n in 2.. {
        let taken = engine.client.query_opt("SELECT 1 FROM sepia.actors WHERE id = $1", &[&id]).map(|r| r.is_some()).unwrap_or(true);
        if !taken {
            break;
        }
        id = format!("{base}_{n}");
    }
    let Ok(password) = actors::fresh_token("sepia_sql") else {
        return (500, no("failed", "The connection couldn't be made.", "Try again in a minute."));
    };
    if let Err(e) = actors::add_service(&mut engine.client, &engine.compiled.ontology, &id, &level, &compartments, &password) {
        // Sepia's own words about the level or a compartment, which quote nothing stored.
        return (400, no("bad_clearance", e.to_string(), "Pick a level and compartments from the lists."));
    }
    let _ = engine.client.execute("INSERT INTO sepia.service_accounts (actor_id, name, made_by, tool, belongs_to) VALUES ($1, $2, $3, $4, $5)", &[&id, &name, &actor.id, &tool, &person]);
    if !engine.log_helper(actor, "service_account.make", &json!({ "id": id, "name": name, "level": level, "compartments": compartments, "tool": tool, "person": person }), "ok") {
        let _ = engine.client.execute("UPDATE sepia.actors SET disabled_at = now() WHERE id = $1", &[&id]);
        return (500, no("audit_failed", "This couldn't be logged, so the connection was revoked again.", "Try again in a minute."));
    }
    (200, json!({ "id": id, "name": name, "tool": tool, "person": person, "level": level, "compartments": compartments, "username": id, "password": password, "sql": sql_address(), "shown_once": true }))
}

/// Changes which tool a BI connection is for, or whose it is. What it reads never changes: that's a new connection.
pub fn change(engine: &mut Engine<'_>, actor: &Actor, id: &str, body: &Value) -> (u16, Value) {
    if !manager(engine, actor) {
        return (403, not_a_manager());
    }
    let (tool, person) = match told(engine, body) {
        Ok(told) => told,
        Err(why) => return (400, why),
    };
    // An account made on the command line has no row of its own yet, so it gets one, made by whoever names it here.
    let kept = engine.client.execute(
        "INSERT INTO sepia.service_accounts (actor_id, name, made_by, made_at, tool, belongs_to)
         SELECT a.id, a.id, $4, a.created_at, $2, $3 FROM sepia.actors a WHERE a.id = $1 AND a.kind = 'service' AND a.disabled_at IS NULL
         ON CONFLICT (actor_id) DO UPDATE SET tool = coalesce($2, service_accounts.tool), belongs_to = coalesce($3, service_accounts.belongs_to)",
        &[&id, &tool, &person, &actor.id],
    );
    match kept {
        Ok(1) => {
            engine.log_helper(actor, "service_account.change", &json!({ "id": id, "tool": tool, "person": person }), "ok");
            (200, json!({ "changed": id }))
        }
        Ok(_) => (404, no("not_found", "There's no such connection, or it's revoked already.", "Look in External tools' list of connected tools.")),
        Err(_) => (500, no("failed", "The connection couldn't be changed.", "Try again in a minute.")),
    }
}

/// Ends an AI client's token, whoever's it is, at once: its next call is refused. Its person may make another.
pub fn revoke_token(engine: &mut Engine<'_>, actor: &Actor, id: i64) -> (u16, Value) {
    if !manager(engine, actor) {
        return (403, not_a_manager());
    }
    let revoked = engine.client.query_opt("UPDATE sepia.ai_tokens SET revoked_at = now() WHERE id = $1 AND revoked_at IS NULL RETURNING actor_id", &[&id]);
    match revoked {
        Ok(Some(row)) => {
            engine.log_helper(actor, "ai_token.revoke", &json!({ "id": id, "person": row.get::<_, String>(0) }), "ok");
            (200, json!({ "revoked": id }))
        }
        Ok(None) => (404, no("not_found", "There's no such AI client, or it's revoked already.", "Look in External tools' list of connected tools.")),
        Err(_) => (500, no("failed", "The AI client couldn't be revoked.", "Try again in a minute.")),
    }
}

/// Revokes a BI connection, at once: its next query is refused.
pub fn revoke(engine: &mut Engine<'_>, actor: &Actor, id: &str) -> (u16, Value) {
    if !manager(engine, actor) {
        return (403, not_a_manager());
    }
    let revoked = engine.client.execute("UPDATE sepia.actors SET disabled_at = now() WHERE id = $1 AND kind = 'service' AND disabled_at IS NULL", &[&id]);
    match revoked {
        Ok(1) => {
            engine.log_helper(actor, "service_account.revoke", &json!({ "id": id }), "ok");
            (200, json!({ "revoked": id }))
        }
        Ok(_) => (404, no("not_found", "There's no such connection, or it's revoked already.", "Look in External tools' list of connected tools.")),
        Err(_) => (500, no("failed", "The connection couldn't be revoked.", "Try again in a minute.")),
    }
}

#[cfg(test)]
mod tests {
    use super::id_for;

    #[test]
    fn an_accounts_id_is_its_name_in_letters_and_digits() {
        assert_eq!(id_for("Power BI, finance"), "bi_power_bi_finance");
        assert_eq!(id_for("  Metabase  "), "bi_metabase");
        assert_eq!(id_for("Größe & Co"), "bi_gr_e_co");
        assert_eq!(id_for("!!!"), "bi_connection");
        assert!(id_for(&"x".repeat(200)).len() <= 40);
    }
}
