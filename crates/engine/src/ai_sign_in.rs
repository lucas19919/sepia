//! Signing in to Sepia from a person's own AI, such as Claude, ChatGPT or Cursor, by its address alone: OAuth 2.1 with
//! PKCE, as MCP's authorization says. The AI sends its person to Sepia, they allow it signed in as themselves, and it
//! gets a token that opens MCP alone, acts as them, runs out in an hour and is renewed. Each connection is a row of
//! `sepia.ai_tokens`, so it's listed and revoked like a token made by hand.

use crate::actors::{self, Actor};
use crate::ai_tokens::{self, no, own};
use crate::engine::Engine;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

/// Where the AI sends its person, one of Sepia's own screens.
pub const ALLOW_PATH: &str = "/connect-ai";
pub const REGISTER_PATH: &str = "/api/oauth/register";
pub const TOKEN_PATH: &str = "/api/oauth/token";
/// Where MCP is served, which is all a token made here opens.
pub const MCP_PATH: &str = "/api/mcp";
pub const RESOURCE_METADATA: &str = "/.well-known/oauth-protected-resource";
pub const SERVER_METADATA: &str = "/.well-known/oauth-authorization-server";

const CODE_MINUTES: i32 = 2;
const TOKEN_SECONDS: i32 = 60 * 60;
/// How long a connection lasts that isn't used.
const IDLE_DAYS: i32 = 30;
/// How long the renewal token before the newest still works, for an AI whose answer got lost on the way.
const LOST_ANSWER_SECONDS: i32 = 60;

const MOST_REDIRECTS: usize = 10;
const LONGEST_REDIRECT: usize = 400;
const LONGEST_NAME: usize = 60;
const LONGEST_STATE: usize = 2000;
const CLIENT: &str = "sepia-client.";
const RENEWAL: &str = "sepia_renew_";

/// The apps on a person's computer that open by an address of their own.
const APPS: [(&str, &str); 3] = [("cursor", "Cursor"), ("vscode", "VS Code"), ("vscode-insiders", "VS Code")];

/// What an AI reads first: whose tokens MCP takes.
pub fn resource_metadata(base: &str) -> Value {
    json!({ "resource": format!("{base}{MCP_PATH}"), "authorization_servers": [base], "bearer_methods_supported": ["header"], "resource_name": "Sepia" })
}

/// What an AI reads next: where to register, where to send its person, and where to get its token.
pub fn server_metadata(base: &str) -> Value {
    json!({
        "issuer": base,
        "authorization_endpoint": format!("{base}{ALLOW_PATH}"),
        "token_endpoint": format!("{base}{TOKEN_PATH}"),
        "registration_endpoint": format!("{base}{REGISTER_PATH}"),
        "response_types_supported": ["code"],
        "response_modes_supported": ["query"],
        "grant_types_supported": ["authorization_code", "refresh_token"],
        "token_endpoint_auth_methods_supported": ["none"],
        "code_challenge_methods_supported": ["S256"],
        "authorization_response_iss_parameter_supported": true,
    })
}

/// A refusal as OAuth writes one.
fn refused(code: &str, why: &str) -> Value {
    json!({ "error": code, "error_description": why })
}

/// Where an AI takes the person back to.
#[derive(Debug, PartialEq)]
struct Back<'a> {
    scheme: &'a str,
    host: &'a str,
    /// The path and the query.
    rest: &'a str,
}

impl Back<'_> {
    fn on_this_computer(&self) -> bool {
        self.scheme != "https"
    }

    /// What the person is shown of it.
    fn shown(&self) -> String {
        match APPS.iter().find(|(scheme, _)| *scheme == self.scheme) {
            Some((_, name)) => name.to_string(),
            None => self.host.to_string(),
        }
    }
}

/// An address an AI may be sent back to: https anywhere, http on the person's own computer, or an app known by name.
/// It's read strictly, so what the person is shown is where the browser goes.
fn back(address: &str) -> Option<Back<'_>> {
    if address.len() > LONGEST_REDIRECT || !address.bytes().all(|b| b.is_ascii_graphic() && !matches!(b, b'@' | b'#' | b'\\' | b'"' | b'<' | b'>')) {
        return None;
    }
    let (scheme, after) = address.split_once("://")?;
    let (authority, rest) = after.split_at(after.find(['/', '?']).unwrap_or(after.len()));
    let (host, port) = match authority.strip_prefix("[::1]") {
        Some("") => ("[::1]", None),
        Some(port) => ("[::1]", Some(port.strip_prefix(':')?)),
        None => authority.split_once(':').map_or((authority, None), |(host, port)| (host, Some(port))),
    };
    let plain = host == "[::1]" || (!host.is_empty() && host.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-')));
    if !plain || port.is_some_and(|p| p.parse::<u16>().is_err()) {
        return None;
    }
    let local = matches!(host, "localhost" | "127.0.0.1" | "[::1]");
    let known = match scheme {
        "https" => true,
        "http" => local,
        _ => APPS.iter().any(|(app, _)| *app == scheme),
    };
    known.then_some(Back { scheme, host, rest })
}

/// Whether an AI that registered `registered` may take the person back to `asked`. On the person's own computer the port
/// is whichever was free.
fn same_place(registered: &str, asked: &str) -> bool {
    if registered == asked {
        return true;
    }
    match (back(registered), back(asked)) {
        (Some(r), Some(a)) => r.scheme == "http" && r == a,
        _ => false,
    }
}

/// A name an AI gives itself, without what could hide or turn round what's beside it.
fn clean(name: &str) -> String {
    let name: String = name.chars().filter(|c| !c.is_control() && !matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}')).take(LONGEST_NAME).collect();
    name.trim().to_string()
}

/// Registers an AI. Anyone may, so nothing is kept: what it said of itself is its id, and it's read back from there.
pub fn register(body: &Value) -> (u16, Value) {
    let given: Vec<&str> = body["redirect_uris"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    let uris: Vec<&str> = given.into_iter().filter(|u| back(u).is_some()).take(MOST_REDIRECTS).collect();
    if uris.is_empty() {
        return (400, refused("invalid_redirect_uri", "Give `redirect_uris` with at least one https address, or an http one on localhost."));
    }
    let name = Some(clean(body["client_name"].as_str().unwrap_or_default())).filter(|n| !n.is_empty()).unwrap_or_else(|| "An AI".to_string());
    let Ok(once) = actors::fresh_token("c") else {
        return (500, refused("server_error", "It couldn't be registered. Try again."));
    };
    let client_id = format!("{CLIENT}{}", URL_SAFE_NO_PAD.encode(json!([name, uris, &once[..18]]).to_string()));
    (201, json!({ "client_id": client_id, "client_name": name, "redirect_uris": uris, "token_endpoint_auth_method": "none", "grant_types": ["authorization_code", "refresh_token"], "response_types": ["code"] }))
}

/// An AI's name and where it may take the person back to, from its id.
fn registered(client_id: &str) -> Option<(String, Vec<String>)> {
    let bytes = URL_SAFE_NO_PAD.decode(client_id.strip_prefix(CLIENT)?).ok()?;
    let said: Value = serde_json::from_slice(&bytes).ok()?;
    let name = clean(said[0].as_str()?);
    let uris: Vec<String> = said[1].as_array()?.iter().filter_map(Value::as_str).map(str::to_string).collect();
    (!name.is_empty() && uris.len() <= MOST_REDIRECTS).then_some((name, uris))
}

/// Adds to an address's query.
fn with_query(address: &str, pairs: &[(&str, &str)]) -> String {
    let mut out = address.to_string();
    for (name, value) in pairs.iter().filter(|(_, v)| !v.is_empty()) {
        out.push(if out.contains('?') { '&' } else { '?' });
        out.push_str(name);
        out.push('=');
        for b in value.bytes() {
            match b {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => out.push(b as char),
                _ => out.push_str(&format!("%{b:02X}")),
            }
        }
    }
    out
}

/// The person's answer to an AI that wants to connect, on Sepia's own screen and signed in as themselves. Without
/// `allow` it says what's asking. With it, it says where to go back to: with a code, or with a no.
pub fn answer(engine: &mut Engine<'_>, actor: &Actor, base: &str, body: &Value) -> (u16, Value) {
    if !own(actor) {
        return (403, no("people_only", "Only a person connects their own AI.", "Sign in to Sepia as yourself."));
    }
    let text = |key: &str| body[key].as_str().unwrap_or_default();
    let again = "Start again in your AI, with the address in Settings, Profile.";
    let (client_id, redirect, state, challenge) = (text("client_id"), text("redirect_uri"), text("state"), text("code_challenge"));
    let Some((name, uris)) = registered(client_id) else {
        return (400, no("unknown_ai", "Sepia doesn't know the AI that sent you here.", again));
    };
    let Some(to) = back(redirect).filter(|_| uris.iter().any(|u| same_place(u, redirect))) else {
        return (400, no("bad_redirect", "This AI asked to be sent somewhere it didn't register.", again));
    };
    let whole = text("response_type") == "code" && text("code_challenge_method") == "S256" && challenge.len() == 43 && state.len() <= LONGEST_STATE;
    if !whole {
        return (400, no("bad_request", "What this AI sent isn't a whole sign-in.", again));
    }
    let resource = text("resource").trim_end_matches('/');
    if !resource.is_empty() && resource != base && resource != format!("{base}{MCP_PATH}") {
        return (400, no("bad_resource", "This AI asked to connect to another address than this Sepia's.", format!("Add Sepia to your AI as {base}{MCP_PATH}.")));
    }
    let Some(allow) = body["allow"].as_bool() else {
        return (200, json!({ "name": name, "back_to": to.shown(), "on_this_computer": to.on_this_computer() }));
    };
    let asked = json!({ "name": name, "back_to": to.shown() });
    if !allow {
        engine.log_helper(actor, "ai_sign_in.refuse", &asked, "ok");
        return (200, json!({ "to": with_query(redirect, &[("error", "access_denied"), ("state", state), ("iss", base)]) }));
    }
    // One that connects again takes its own connection's place, so it's never one too many.
    let known = engine.client.query_opt("SELECT 1 FROM sepia.ai_tokens WHERE actor_id = $1 AND client_id = $2 AND revoked_at IS NULL LIMIT 1", &[&actor.id, &client_id]).ok().flatten().is_some();
    if !known && ai_tokens::working(engine, actor) >= ai_tokens::MOST_TOKENS {
        return (400, ai_tokens::too_many());
    }
    let failed = || (500, no("failed", "The sign-in couldn't be kept.", "Try again in a minute."));
    let Ok(code) = actors::fresh_token("sepia_code") else { return failed() };
    if !engine.log_helper(actor, "ai_sign_in.allow", &asked, "ok") {
        return (500, no("audit_failed", "This couldn't be logged, so the AI wasn't connected.", "Try again in a minute."));
    }
    let _ = engine.client.execute("DELETE FROM sepia.ai_sign_ins WHERE ends_at < now() - interval '1 day'", &[]);
    let kept = engine.client.execute(
        "INSERT INTO sepia.ai_sign_ins (code_hash, actor_id, client_id, name, redirect_uri, challenge, ends_at) VALUES ($1, $2, $3, $4, $5, $6, now() + make_interval(mins => $7))",
        &[&actors::token_hash(&code), &actor.id, &client_id, &name, &redirect, &challenge, &CODE_MINUTES],
    );
    if kept.is_err() {
        return failed();
    }
    (200, json!({ "to": with_query(redirect, &[("code", &code), ("state", state), ("iss", base)]) }))
}

/// Gives an AI its token for a code, or a new one for its renewal token. Nobody is signed in here: what it sends is what
/// it has to show.
pub fn token(engine: &mut Engine<'_>, base: &str, form: &BTreeMap<String, String>) -> (u16, Value) {
    let text = |key: &str| form.get(key).map(String::as_str).unwrap_or_default();
    let resource = text("resource").trim_end_matches('/');
    if !resource.is_empty() && resource != base && resource != format!("{base}{MCP_PATH}") {
        return (400, refused("invalid_target", "`resource` isn't this Sepia's MCP address."));
    }
    let given = match text("grant_type") {
        "authorization_code" => by_code(engine, text("code"), text("client_id"), text("redirect_uri"), text("code_verifier")),
        "refresh_token" => by_renewal(engine, text("refresh_token"), text("client_id")),
        _ => return (400, refused("unsupported_grant_type", "`grant_type` is authorization_code or refresh_token.")),
    };
    match given {
        Ok(Some((access, renewal))) => (200, json!({ "access_token": access, "token_type": "Bearer", "expires_in": TOKEN_SECONDS, "refresh_token": renewal })),
        Ok(None) => (400, refused("invalid_grant", "This sign-in has ended or was used already. Sign in again.")),
        Err(e) => {
            eprintln!("sepia: an AI's sign-in couldn't be finished: {e}");
            (503, refused("temporarily_unavailable", "Sepia can't reach its store just now. Try again in a minute."))
        }
    }
}

/// An access token and a renewal token.
type Given = Result<Option<(String, String)>, Box<dyn std::error::Error>>;

/// A renewal token names its connection's family and a secret that's new each time, so an old one that's used again is
/// known for what it is.
fn renewal(family: &str) -> Result<String, Box<dyn std::error::Error>> {
    Ok(format!("{RENEWAL}{family}.{}", &actors::fresh_token("r")?[2..]))
}

fn last_four(token: &str) -> &str {
    &token[token.len() - 4..]
}

/// Puts a step an AI took without its person on the record as theirs.
fn on_record(engine: &mut Engine<'_>, person: &str, what: &str, id: i64, outcome: &str) -> bool {
    let ontology = &engine.compiled.ontology;
    match actors::current(&mut engine.client, ontology, person) {
        Ok(actor) => engine.log_helper(&actor, what, &json!({ "id": id }), outcome),
        Err(_) => false,
    }
}

fn revoke(engine: &mut Engine<'_>, id: i64) -> Result<(), postgres::Error> {
    engine.client.execute("UPDATE sepia.ai_tokens SET revoked_at = now() WHERE id = $1 AND revoked_at IS NULL", &[&id]).map(|_| ())
}

fn by_code(engine: &mut Engine<'_>, code: &str, client_id: &str, redirect: &str, verifier: &str) -> Given {
    let hashed = actors::token_hash(code);
    // The code is used up before anything else is looked at, so it's tried once, whoever has it.
    let taken = engine.client.query_opt(
        "UPDATE sepia.ai_sign_ins s SET used_at = now() FROM sepia.actors a
          WHERE s.code_hash = $1 AND s.used_at IS NULL AND s.ends_at > now() AND a.id = s.actor_id AND a.disabled_at IS NULL AND a.kind = 'person'
          RETURNING s.actor_id, s.client_id, s.name, s.redirect_uri, s.challenge",
        &[&hashed],
    )?;
    let Some(row) = taken else {
        // A code used a second time was seen by someone else, so the connection it made ends.
        let made = engine.client.query_opt("SELECT token_id, actor_id FROM sepia.ai_sign_ins WHERE code_hash = $1 AND token_id IS NOT NULL", &[&hashed])?;
        if let Some(made) = made {
            revoke(engine, made.get(0))?;
            on_record(engine, made.get(1), "ai_sign_in.code_used_again", made.get(0), "refused");
        }
        return Ok(None);
    };
    let (person, client, name, to, challenge): (String, String, String, String, String) = (row.get(0), row.get(1), row.get(2), row.get(3), row.get(4));
    let proven = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes())) == challenge;
    if client != client_id || to != redirect || !proven {
        return Ok(None);
    }
    let access = actors::fresh_token(actors::SIGNED_IN_AI.trim_end_matches('_'))?;
    let family = actors::fresh_token("f")?[2..].to_string();
    let renew = renewal(&family)?;
    let mut txn = engine.client.transaction()?;
    txn.execute("UPDATE sepia.ai_tokens SET revoked_at = now() WHERE actor_id = $1 AND client_id = $2 AND revoked_at IS NULL", &[&person, &client])?;
    let id: i64 = txn
        .query_one(
            "INSERT INTO sepia.ai_tokens (actor_id, name, token_hash, last_four, client_id, ends_at, renewal_family, renewal_hash, renewed_at, renewal_ends_at)
             VALUES ($1, $2, $3, $4, $5, now() + make_interval(secs => $6), $7, $8, now(), now() + make_interval(days => $9)) RETURNING id",
            &[&person, &name, &actors::token_hash(&access), &last_four(&access), &client, &f64::from(TOKEN_SECONDS), &actors::token_hash(&family), &actors::token_hash(&renew), &IDLE_DAYS],
        )?
        .get(0);
    txn.execute("UPDATE sepia.ai_sign_ins SET token_id = $2 WHERE code_hash = $1", &[&hashed, &id])?;
    txn.commit()?;
    if !on_record(engine, &person, "ai_sign_in.connect", id, "ok") {
        revoke(engine, id)?;
        return Err("its connection couldn't be logged, so it was ended again".into());
    }
    Ok(Some((access, renew)))
}

fn by_renewal(engine: &mut Engine<'_>, given: &str, client_id: &str) -> Given {
    let Some((family, _)) = given.strip_prefix(RENEWAL).and_then(|rest| rest.split_once('.')) else { return Ok(None) };
    let (hashed, family_hash) = (actors::token_hash(given), actors::token_hash(family));
    let (access, renew) = (actors::fresh_token(actors::SIGNED_IN_AI.trim_end_matches('_'))?, renewal(family)?);
    let mut txn = engine.client.transaction()?;
    let row = txn.query_opt(
        "SELECT t.id, t.actor_id, t.client_id, t.renewal_hash = $2 OR (t.renewal_before = $2 AND t.renewed_at > now() - make_interval(secs => $3))
           FROM sepia.ai_tokens t JOIN sepia.actors a ON a.id = t.actor_id
          WHERE t.renewal_family = $1 AND t.revoked_at IS NULL AND t.renewal_ends_at > now() AND a.disabled_at IS NULL AND a.kind = 'person'
            FOR UPDATE OF t",
        &[&family_hash, &hashed, &f64::from(LOST_ANSWER_SECONDS)],
    )?;
    let Some(row) = row else { return Ok(None) };
    let (id, person, client, good): (i64, String, Option<String>, Option<bool>) = (row.get(0), row.get(1), row.get(2), row.get(3));
    if good != Some(true) {
        // An old renewal token means two are using this connection, and only one of them is the person's AI.
        txn.execute("UPDATE sepia.ai_tokens SET revoked_at = now() WHERE id = $1", &[&id])?;
        txn.commit()?;
        on_record(engine, &person, "ai_sign_in.renewal_used_again", id, "refused");
        return Ok(None);
    }
    if client.as_deref() != Some(client_id) {
        return Ok(None);
    }
    txn.execute(
        "UPDATE sepia.ai_tokens SET token_hash = $2, last_four = $3, ends_at = now() + make_interval(secs => $4), renewal_before = renewal_hash, renewal_hash = $5, renewed_at = now(), renewal_ends_at = now() + make_interval(days => $6)
          WHERE id = $1",
        &[&id, &actors::token_hash(&access), &last_four(&access), &f64::from(TOKEN_SECONDS), &actors::token_hash(&renew), &IDLE_DAYS],
    )?;
    txn.commit()?;
    Ok(Some((access, renew)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_ai_is_only_sent_where_the_person_was_shown() {
        for good in ["https://claude.ai/api/mcp/auth_callback", "https://chatgpt.com/connector/oauth/a?b=c", "http://localhost:3118/callback", "http://127.0.0.1/callback", "http://[::1]:80/", "cursor://anysphere.cursor-mcp/oauth/callback"] {
            assert!(back(good).is_some(), "{good}");
        }
        for bad in [
            "http://claude.ai/callback",
            "https://claude.ai@evil.example/callback",
            "https://claude.ai\\@evil.example/",
            "https://evil.example#claude.ai",
            "https://localhost:port/",
            "http://localhost.evil.example/callback",
            "javascript://localhost/%0aalert(1)",
            "data://x/",
            "https:///callback",
            "claude.ai/callback",
        ] {
            assert!(back(bad).is_none(), "{bad}");
        }
        assert_eq!(back("https://claude.ai:8443/x").unwrap().shown(), "claude.ai");
        assert!(same_place("http://localhost/callback", "http://localhost:51234/callback"));
        assert!(!same_place("http://localhost/callback", "http://localhost:51234/other"));
        assert!(!same_place("http://localhost/callback", "http://127.0.0.1:51234/callback"));
        assert!(!same_place("https://claude.ai/callback", "https://claude.ai:8443/callback"));
    }

    #[test]
    fn an_ai_is_known_by_what_it_registered() {
        let (status, made) = register(&json!({ "client_name": "Claude\u{202e}\n Code", "redirect_uris": ["http://localhost/callback", "ftp://x/"] }));
        assert_eq!(status, 201, "{made}");
        assert_eq!(registered(made["client_id"].as_str().unwrap()), Some(("Claude Code".to_string(), vec!["http://localhost/callback".to_string()])));
        assert_eq!(register(&json!({ "client_name": "x", "redirect_uris": ["http://evil.example/"] })).0, 400);
        assert_eq!(registered("sepia-client.nonsense"), None);
    }
}
