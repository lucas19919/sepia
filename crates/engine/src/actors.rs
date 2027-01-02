//! Accounts. People, agents and services are the same kind of thing: an id, a level and compartments,
//! and a token. Only the token's hash is stored. A person can also have a password, for signing in from a browser,
//! and only its argon2 hash is stored.

use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use argon2::Argon2;
use postgres::Client;
use postgres::types::Type;
use sepia_ontology::check::Need;
use sepia_ontology::model::Ontology;
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::error::Error;

#[derive(Debug, Clone)]
pub struct Actor {
    pub id: String,
    pub kind: String,
    /// The person an agent works for, who can't be the one to approve what it proposes.
    pub works_for: Option<String>,
    /// The session this is acting through, if a reasoning loop is asking rather than the account itself. Whatever
    /// a model does on someone's behalf is logged as that, and doesn't count as that person's eyes.
    pub via: Option<String>,
    /// What the actor is cleared for after its model's limit, which is the only clearance that counts.
    pub clearance: Need,
}

fn hash(token: &str) -> String {
    Sha256::digest(token.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

fn new_token() -> Result<String, Box<dyn Error>> {
    fresh_token("sepia")
}

/// A new secret of 32 random bytes, written `PREFIX_hex`, such as a sealing link's `seal_...` or an AI's `sepia_mcp_...`.
pub fn fresh_token(prefix: &str) -> Result<String, Box<dyn Error>> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|e| e.to_string())?;
    Ok(format!("{prefix}_{}", bytes.iter().map(|b| format!("{b:02x}")).collect::<String>()))
}

/// A token's hash, as the store keeps it, never the token.
pub fn token_hash(token: &str) -> String {
    hash(token)
}

/// A person's tokens for their own AI, made in Settings' Me: each named, shown once, and acting as its person.
/// What's kept is its hash and its last four characters, so the list can tell them apart.
pub fn make_ai_token(client: &mut Client, person: &str, name: &str) -> Result<(i64, String), Box<dyn Error>> {
    let token = fresh_token("sepia_mcp")?;
    let last_four: String = token.chars().rev().take(4).collect::<Vec<_>>().into_iter().rev().collect();
    let row = client.query_one("INSERT INTO sepia.ai_tokens (actor_id, name, token_hash, last_four) VALUES ($1, $2, $3, $4) RETURNING id", &[&person, &name, &hash(&token), &last_four])?;
    Ok((row.get(0), token))
}

/// How a token starts that an AI got by its person signing in (`ai_sign_in`). It opens MCP and nothing else.
pub const SIGNED_IN_AI: &str = "sepia_ai_";

/// What an MCP session belongs to: the connection an AI signed in with, which stays the same when its token is renewed,
/// or else the token itself.
pub fn session_owner(client: &mut Client, token: &str) -> String {
    let hashed = hash(token);
    if !token.starts_with(SIGNED_IN_AI) {
        return hashed;
    }
    let row = client.query_opt("SELECT id FROM sepia.ai_tokens WHERE token_hash = $1 AND revoked_at IS NULL", &[&hashed]).ok().flatten();
    row.map(|r| format!("ai:{}", r.get::<_, i64>(0))).unwrap_or(hashed)
}

/// The name a person gave the AI token this is, if it's one that still works, so what it drafts can say which AI.
pub fn ai_token_name(client: &mut Client, token: &str) -> Option<String> {
    client.query_opt("SELECT name FROM sepia.ai_tokens WHERE token_hash = $1 AND revoked_at IS NULL", &[&hash(token)]).ok().flatten().map(|r| r.get(0))
}

/// Keeps which program an AI token is used from, by the name it gave as it connected over MCP, such as `claude-code`, so
/// External tools can say so. It's the program's own word, so it's cut short and used only to show and filter by.
pub fn ai_token_client(client: &mut Client, token: &str, program: &str) {
    let program: String = program.chars().filter(|c| !c.is_control()).take(60).collect();
    let program = program.trim();
    if !program.is_empty() {
        let _ = client.execute("UPDATE sepia.ai_tokens SET client = $2 WHERE token_hash = $1 AND revoked_at IS NULL AND client IS DISTINCT FROM $2", &[&hash(token), &program]);
    }
}

fn level_index(ont: &Ontology, level: &str) -> Result<usize, Box<dyn Error>> {
    ont.levels.iter().position(|l| l == level).ok_or_else(|| format!("`{level}` isn't a level. The levels are {}.", ont.levels.join(", ")).into())
}

/// Registers an actor and returns its token, which can't be shown again.
pub fn add(client: &mut Client, ont: &Ontology, id: &str, kind: &str, level: &str, compartments: &[String], model_limit: Option<&str>) -> Result<String, Box<dyn Error>> {
    add_in(client, ont, id, kind, level, compartments, model_limit)
}

/// The same, as part of something bigger.
pub fn add_in<C: postgres::GenericClient>(
    client: &mut C,
    ont: &Ontology,
    id: &str,
    kind: &str,
    level: &str,
    compartments: &[String],
    model_limit: Option<&str>,
) -> Result<String, Box<dyn Error>> {
    level_index(ont, level)?;
    if let Some(limit) = model_limit {
        level_index(ont, limit)?;
    }
    if let Some(unknown) = compartments.iter().find(|c| !ont.compartments.contains(c)) {
        return Err(format!("`{unknown}` isn't a compartment. The compartments are {}.", ont.compartments.join(", ")).into());
    }
    let token = new_token()?;
    insert(client, id, kind, level, compartments, model_limit, &token)?;
    Ok(token)
}

/// The shortest secret a service account may be given.
const SHORTEST_SECRET: usize = 32;

/// Registers a service account whose secret was set where Sepia runs, as an environment variable, so it's never shown,
/// printed or written anywhere. Only its hash is kept, the same as a token's.
pub fn add_service(client: &mut Client, ont: &Ontology, id: &str, level: &str, compartments: &[String], secret: &str) -> Result<(), Box<dyn Error>> {
    level_index(ont, level)?;
    if let Some(unknown) = compartments.iter().find(|c| !ont.compartments.contains(c)) {
        return Err(format!("`{unknown}` isn't a compartment. The compartments are {}.", ont.compartments.join(", ")).into());
    }
    if secret.chars().count() < SHORTEST_SECRET {
        return Err(format!("A service account's secret needs at least {SHORTEST_SECRET} characters. Make one with a password manager, and set it again.").into());
    }
    insert(client, id, "service", level, compartments, None, secret)
}

fn insert<C: postgres::GenericClient>(client: &mut C, id: &str, kind: &str, level: &str, compartments: &[String], model_limit: Option<&str>, token: &str) -> Result<(), Box<dyn Error>> {
    if id == crate::health::SEPIA {
        return Err(format!("`{id}` is the name Sepia's own steps go by, so no account can have it. Pick another name.").into());
    }
    client.execute(
        "INSERT INTO sepia.actors (id, kind, level, compartments, model_limit, token_hash) VALUES ($1, $2, $3, $4, $5, $6)",
        &[&id, &kind, &level, &compartments, &model_limit, &hash(token)],
    )?;
    Ok(())
}

const SHORTEST_PASSWORD: usize = 12;

/// How many wrong passwords for one name from one address, in `QUIET_MINUTES`, before that address waits. Only the
/// address that guessed waits, so a stranger guessing someone's password can't keep that person out.
const MOST_FAILURES: i64 = 10;
const QUIET_MINUTES: i32 = 15;
/// How many wrong passwords for one name from every address together, in `QUIET_MINUTES`, before each address gets
/// only `TRIES_WHILE_GUESSED` of its own. So guessing from many addresses is slowed down further, and the person
/// whose name it is can still sign in from their own address, with a few tries.
const MOST_FAILURES_FOR_A_NAME: i64 = 50;
const TRIES_WHILE_GUESSED: i64 = 3;

/// Why signing in was refused, in words that can be shown to whoever tried. Anything else that goes wrong, such as
/// the store failing, comes back as another error, for the server's log and not the screen.
#[derive(Debug)]
pub struct Refused {
    /// What goes on the record: `no_match` or `too_many`.
    pub code: &'static str,
    pub message: String,
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl Error for Refused {}

fn hash_password(password: &str) -> Result<String, Box<dyn Error>> {
    let mut salt = [0u8; 16];
    getrandom::fill(&mut salt).map_err(|e| e.to_string())?;
    let salt = SaltString::encode_b64(&salt).map_err(|e| e.to_string())?;
    Ok(Argon2::default().hash_password(password.as_bytes(), &salt).map_err(|e| e.to_string())?.to_string())
}

/// A password checked and hashed, ready to be kept. It says in plain words what's wrong with one that won't do.
pub fn hashed_password(password: &str) -> Result<String, String> {
    if password.chars().count() < SHORTEST_PASSWORD {
        return Err(format!("A password needs at least {SHORTEST_PASSWORD} characters."));
    }
    hash_password(password).map_err(|_| "The password couldn't be prepared to keep. Try again, or choose another.".to_string())
}

/// Keeps a person's password, hashed already, as part of something bigger, so it's undone with the rest if anything
/// else fails. Every browser signed in as them has to sign in again. It says how many people it changed: none if `id`
/// isn't a person.
pub fn keep_password_in<C: postgres::GenericClient>(client: &mut C, id: &str, hashed: &str) -> Result<u64, postgres::Error> {
    let changed = client.execute("UPDATE sepia.actors SET password_hash = $2 WHERE id = $1 AND kind = 'person'", &[&id, &hashed])?;
    if changed > 0 {
        client.execute("DELETE FROM sepia.logins WHERE actor_id = $1", &[&id])?;
    }
    Ok(changed)
}

/// Sets a person's password. Every browser signed in as them has to sign in again.
pub fn set_password(client: &mut Client, id: &str, password: &str) -> Result<(), Box<dyn Error>> {
    if password.chars().count() < SHORTEST_PASSWORD {
        return Err(format!("A password needs at least {SHORTEST_PASSWORD} characters.").into());
    }
    let hashed = hash_password(password)?;
    let changed = client.execute("UPDATE sepia.actors SET password_hash = $2 WHERE id = $1 AND kind = 'person'", &[&id, &hashed])?;
    if changed == 0 {
        return Err(format!("`{id}` isn't a person with an account.").into());
    }
    client.execute("DELETE FROM sepia.logins WHERE actor_id = $1", &[&id])?;
    Ok(())
}

/// Signs a person in, and returns what their browser keeps in its cookie. A wrong name and a wrong password look
/// the same, and take as long, so trying names says nothing about which exist. `source` is the address the try came
/// from: too many wrong passwords hold back that address, or its /64 for IPv6, not the name (see `MOST_FAILURES`).
pub fn sign_in(client: &mut Client, name: &str, password: &str, source: &str) -> Result<String, Box<dyn Error>> {
    let source = crate::public::neighbourhood(source);
    let refused = || Refused { code: "no_match", message: "That name and password don't match an account that can sign in.".to_string() };
    let recent = client.query_one(
        &format!(
            "SELECT count(*), count(*) FILTER (WHERE source = $2) FROM sepia.sign_in_failures WHERE name = $1 AND at > now() - interval '{QUIET_MINUTES} minutes'"
        ),
        &[&name, &source],
    )?;
    let (for_name, from_here): (i64, i64) = (recent.get(0), recent.get(1));
    let allowed = if for_name >= MOST_FAILURES_FOR_A_NAME { TRIES_WHILE_GUESSED } else { MOST_FAILURES };
    if from_here >= allowed {
        return Err(Box::new(Refused {
            code: "too_many",
            message: format!("Too many wrong passwords for this name from here. Try again in {QUIET_MINUTES} minutes, or ask an admin to set a new password."),
        }));
    }
    let stored: Option<String> = client
        .query_opt("SELECT password_hash FROM sepia.actors WHERE id = $1 AND kind = 'person' AND disabled_at IS NULL", &[&name])?
        .and_then(|row| row.get(0));
    let matches = match stored.as_deref().and_then(|s| PasswordHash::new(s).ok()) {
        Some(found) => Argon2::default().verify_password(password.as_bytes(), &found).is_ok(),
        None => {
            hash_password(password)?;
            false
        }
    };
    if !matches {
        client.execute("INSERT INTO sepia.sign_in_failures (name, source) VALUES ($1, $2)", &[&name, &source])?;
        return Err(Box::new(refused()));
    }
    // Signing in clears only this address's wrong passwords, so a stranger's guesses still count against the stranger.
    client.execute(
        "DELETE FROM sepia.sign_in_failures WHERE (name = $1 AND source IS NOT DISTINCT FROM $2) OR at < now() - interval '1 day'",
        &[&name, &source],
    )?;
    start_login(client, name)
}

/// A new login for a person who has proved who they are, by password or through the firm's identity provider.
pub fn start_login(client: &mut Client, id: &str) -> Result<String, Box<dyn Error>> {
    let token = new_token()?;
    client.execute(
        &format!("INSERT INTO sepia.logins (token_hash, actor_id, ends_at) VALUES ($1, $2, now() + interval '{LOGIN_HOURS} hours')"),
        &[&hash(&token), &id],
    )?;
    Ok(token)
}

/// How long a browser stays signed in.
pub const LOGIN_HOURS: i32 = 12;

/// Who a browser is signed in as, while that lasts, noting at most once a minute that it was seen.
pub fn signed_in(client: &mut Client, ont: &Ontology, token: &str) -> Result<Actor, Box<dyn Error>> {
    let (actor, stale) = login(client, ont, token)?;
    if stale {
        client.execute("UPDATE sepia.logins SET seen_at = now() WHERE token_hash = $1", &[&hash(token)])?;
    }
    Ok(actor)
}

/// Who a sign-in is for, if it hasn't ended, at their clearance now. Unlike `signed_in`, it's only a look: it doesn't
/// count as the browser being seen, so a stream left open doesn't keep a sign-in looking used.
pub fn still_signed_in(client: &mut Client, ont: &Ontology, token: &str) -> Result<Actor, Box<dyn Error>> {
    Ok(login(client, ont, token)?.0)
}

/// Whose sign-in this is, and whether it's a minute since it was last seen. The account is read as it stands, so
/// disabling it counts at once. Every request asks this first, so it's one trip to the store.
fn login(client: &mut Client, ont: &Ontology, token: &str) -> Result<(Actor, bool), Box<dyn Error>> {
    let row = client
        .query_typed_opt(
            "SELECT a.id, a.kind, a.level, a.compartments, a.model_limit, a.works_for, l.seen_at < now() - interval '1 minute'
             FROM sepia.logins l JOIN sepia.actors a ON a.id = l.actor_id
             WHERE l.token_hash = $1 AND l.ends_at > now() AND a.disabled_at IS NULL",
            &[(&hash(token), Type::TEXT)],
        )?
        .ok_or("That sign-in has ended, or its account can't be used.")?;
    Ok((actor_from(ont, &row)?, row.get(6)))
}

pub fn sign_out(client: &mut Client, token: &str) -> Result<(), Box<dyn Error>> {
    client.execute("DELETE FROM sepia.logins WHERE token_hash = $1 OR ends_at < now()", &[&hash(token)])?;
    Ok(())
}

/// Ends everything an account signs in with, as part of something bigger: every browser's sign-in, and its token, which
/// is replaced by one nobody holds, so an MCP or API client using the old one gets 401 on its next call. The token
/// isn't given back: someone who may manage gives a new one if the account is used again.
pub fn revoke_in<C: postgres::GenericClient>(client: &mut C, id: &str) -> Result<(), Box<dyn Error>> {
    client.execute("DELETE FROM sepia.logins WHERE actor_id = $1", &[&id])?;
    client.execute("UPDATE sepia.actors SET token_hash = $2 WHERE id = $1", &[&id, &hash(&new_token()?)])?;
    client.execute("UPDATE sepia.ai_tokens SET revoked_at = now() WHERE actor_id = $1 AND revoked_at IS NULL", &[&id])?;
    client.execute("DELETE FROM sepia.ai_sign_ins WHERE actor_id = $1", &[&id])?;
    Ok(())
}

/// Says which person an agent works for.
pub fn set_works_for(client: &mut Client, id: &str, person: &str) -> Result<(), Box<dyn Error>> {
    let found = client.query_opt("SELECT 1 FROM sepia.actors WHERE id = $1 AND kind = 'person'", &[&person])?;
    if found.is_none() {
        return Err(format!("`{person}` isn't a person with an account.").into());
    }
    client.execute("UPDATE sepia.actors SET works_for = $2 WHERE id = $1", &[&id, &person])?;
    Ok(())
}

/// The account a token belongs to, in any state, for putting a refused call on the record.
pub fn id_of(client: &mut Client, token: &str) -> Option<String> {
    let hashed = hash(token);
    client
        .query_opt("SELECT id FROM sepia.actors WHERE token_hash = $1 UNION ALL SELECT actor_id FROM sepia.ai_tokens WHERE token_hash = $1 LIMIT 1", &[&hashed])
        .ok()
        .flatten()
        .map(|row| row.get(0))
}

/// Finds who a token belongs to: an account's own token, or one a person made for their AI, which acts as them while
/// it isn't revoked. Anything wrong with the account stops here, so it fails closed.
pub fn authenticate(client: &mut Client, ont: &Ontology, token: &str) -> Result<Actor, Box<dyn Error>> {
    let hashed = hash(token);
    let own = client.query_opt("SELECT id, kind, level, compartments, model_limit, works_for FROM sepia.actors WHERE token_hash = $1 AND disabled_at IS NULL", &[&hashed])?;
    let row = match own {
        Some(row) => row,
        None => {
            let row = client
                .query_opt(
                    "SELECT a.id, a.kind, a.level, a.compartments, a.model_limit, a.works_for FROM sepia.ai_tokens t JOIN sepia.actors a ON a.id = t.actor_id
                      WHERE t.token_hash = $1 AND t.revoked_at IS NULL AND (t.ends_at IS NULL OR t.ends_at > now()) AND a.disabled_at IS NULL AND a.kind = 'person'",
                    &[&hashed],
                )?
                .ok_or("That token doesn't belong to an account.")?;
            // When it was last used, for the list in Settings' Me, at most once a minute.
            client.execute("UPDATE sepia.ai_tokens SET used_at = now() WHERE token_hash = $1 AND (used_at IS NULL OR used_at < now() - interval '1 minute')", &[&hashed])?;
            row
        }
    };
    actor_from(ont, &row)
}

/// The account as it stands now, for something that runs on its behalf over many calls.
pub fn current(client: &mut Client, ont: &Ontology, id: &str) -> Result<Actor, Box<dyn Error>> {
    let row = client
        .query_opt("SELECT id, kind, level, compartments, model_limit, works_for FROM sepia.actors WHERE id = $1 AND disabled_at IS NULL", &[&id])?
        .ok_or("That account can't be used.")?;
    actor_from(ont, &row)
}

fn actor_from(ont: &Ontology, row: &postgres::Row) -> Result<Actor, Box<dyn Error>> {
    let level: String = row.get(2);
    let mut effective = level_index(ont, &level)?;
    if let Some(limit) = row.get::<_, Option<String>>(4) {
        effective = effective.min(level_index(ont, &limit)?);
    }
    let compartments: Vec<String> = row.get(3);
    Ok(Actor {
        id: row.get(0),
        kind: row.get(1),
        works_for: row.get(5),
        via: None,
        clearance: Need { level: effective, compartments: compartments.into_iter().collect::<BTreeSet<_>>() },
    })
}
