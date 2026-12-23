//! Tokens a person makes for their own AI, in Settings' Me: Claude Code, Antigravity or any
//! other client that speaks MCP. Each is named for the client it's given to, shown once, and acts as its person at
//! their clearance as it stands, so every call it makes is on the audit log as them, through `mcp` or `api`. Only its
//! hash and last four characters are kept (`sepia.ai_tokens`). Revoking one ends it at once, and so does the person
//! being deactivated (`actors::revoke_in`).
//!
//! Making, listing and revoking are a person's own, signed in to Sepia, never done with a token, and each is on the
//! audit log, without the token.

use crate::actors::{self, Actor};
use crate::engine::Engine;
use serde_json::{Value, json};

/// The longest name a token may have.
const LONGEST_NAME: usize = 80;

/// How many tokens a person may have working at once.
const MOST_TOKENS: i64 = 20;

fn no(code: &str, message: impl Into<String>, fix: impl Into<String>) -> Value {
    json!({ "error": code, "message": message.into(), "fix": fix.into() })
}

/// Whether this is a person signed in as themselves, who may make and revoke their own tokens.
fn own(actor: &Actor) -> bool {
    actor.kind == "person" && actor.via.is_none()
}

/// The address an AI connects to, if the address people reach Sepia at is set.
fn address() -> Option<String> {
    std::env::var(crate::production::PUBLIC_URL_ENV).ok().map(|u| format!("{}/api/mcp", u.trim().trim_end_matches('/'))).filter(|u| u.starts_with("http"))
}

/// The person's tokens, newest first, each by its name, when it was made and last used, and its last four characters.
pub fn list(engine: &mut Engine<'_>, actor: &Actor) -> Value {
    if !own(actor) {
        return no("people_only", "Tokens for an AI are a person's own.", "Sign in to Sepia as yourself.");
    }
    let rows = engine
        .client
        .query("SELECT id, name, made_at::text, used_at::text, last_four FROM sepia.ai_tokens WHERE actor_id = $1 AND revoked_at IS NULL ORDER BY made_at DESC", &[&actor.id])
        .unwrap_or_default();
    let tokens: Vec<Value> = rows
        .iter()
        .map(|r| json!({ "id": r.get::<_, i64>(0), "name": r.get::<_, String>(1), "made_at": r.get::<_, String>(2), "used_at": r.get::<_, Option<String>>(3), "last_four": r.get::<_, String>(4) }))
        .collect();
    json!({ "tokens": tokens, "address": address(), "path": "/api/mcp" })
}

/// Makes a token for the person's AI, named by `name`, and gives it back this once.
pub fn make(engine: &mut Engine<'_>, actor: &Actor, body: &Value) -> (u16, Value) {
    if !own(actor) {
        return (403, no("people_only", "Tokens for an AI are a person's own.", "Sign in to Sepia as yourself."));
    }
    let name = body["name"].as_str().map(str::trim).unwrap_or_default().to_string();
    if name.is_empty() || name.chars().count() > LONGEST_NAME || name.chars().any(char::is_control) {
        return (400, no("bad_name", "Name the token for the AI you'll give it to.", format!("Use a name of up to {LONGEST_NAME} characters, such as Claude Code on the laptop.")));
    }
    let working: i64 = engine.client.query_one("SELECT count(*) FROM sepia.ai_tokens WHERE actor_id = $1 AND revoked_at IS NULL", &[&actor.id]).map(|r| r.get(0)).unwrap_or(0);
    if working >= MOST_TOKENS {
        return (400, no("too_many_tokens", format!("You have {MOST_TOKENS} tokens working, the most one person may have."), "Revoke one you no longer use first."));
    }
    let made = actors::make_ai_token(&mut engine.client, &actor.id, &name);
    let Ok((id, token)) = made else {
        return (500, no("failed", "The token couldn't be made.", "Try again in a minute."));
    };
    if !engine.log_helper(actor, "ai_token.make", &json!({ "id": id, "name": name }), "ok") {
        let _ = engine.client.execute("UPDATE sepia.ai_tokens SET revoked_at = now() WHERE id = $1", &[&id]);
        return (500, no("audit_failed", "This couldn't be logged, so the token was revoked again.", "Try again in a minute."));
    }
    (200, json!({ "id": id, "name": name, "token": token, "address": address(), "path": "/api/mcp", "shown_once": true }))
}

/// Revokes one of the person's own tokens, at once.
pub fn revoke(engine: &mut Engine<'_>, actor: &Actor, id: i64) -> (u16, Value) {
    if !own(actor) {
        return (403, no("people_only", "Tokens for an AI are a person's own.", "Sign in to Sepia as yourself."));
    }
    let revoked = engine.client.execute("UPDATE sepia.ai_tokens SET revoked_at = now() WHERE id = $1 AND actor_id = $2 AND revoked_at IS NULL", &[&id, &actor.id]);
    match revoked {
        Ok(1) => {
            engine.log_helper(actor, "ai_token.revoke", &json!({ "id": id }), "ok");
            (200, json!({ "revoked": id }))
        }
        Ok(_) => (404, no("not_found", "There's no such token of yours.", "Pick one from the list.")),
        Err(_) => (500, no("failed", "The token couldn't be revoked.", "Try again in a minute.")),
    }
}
