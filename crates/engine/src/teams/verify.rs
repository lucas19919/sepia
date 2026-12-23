//! Whether an activity is the Bot Framework's own, checked as the Bot Framework says a bot should check it, before
//! anything in it is read or done:
//!
//! - It comes with a bearer token, a JWT signed with RS256 by a key the Bot Framework publishes: its OpenID metadata
//!   names where its keys are, and the key must be one of them, by its `kid`. A key that lists the channels it signs
//!   for (`endorsements`) must list the activity's.
//! - The token was issued by the Bot Framework (`https://api.botframework.com`), for this bot (its audience is the
//!   app id), and hasn't expired, allowing five minutes for clocks that differ.
//! - Its `serviceurl` claim is the activity's own `serviceUrl`, so a token can't be moved onto another activity.
//!
//! The keys are fetched from the metadata and kept for a day, and fetched again sooner only for a key not seen yet, at
//! most every five minutes, so a token naming a made-up key can't make Sepia fetch them over and over. The metadata's
//! address is fixed (`super::OPENID_URL`), and it and the keys are only read from the Bot Framework's own host. Tests
//! point the metadata at a local fake with keys of its own, which works only where `SEPIA_ALLOW_LOCAL_SERVICES=1` is
//! set.

use jsonwebtoken::errors::ErrorKind;
use jsonwebtoken::{Algorithm, DecodingKey, Validation};
use serde_json::Value;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Who issues the tokens the Bot Framework sends with an activity.
pub const ISSUER: &str = "https://api.botframework.com";
/// How far clocks may differ, as the Bot Framework allows.
const SKEW_SECONDS: u64 = 300;
const KEEP_KEYS: Duration = Duration::from_secs(24 * 3600);
const REFETCH_AT_MOST_EVERY: Duration = Duration::from_secs(300);

struct Keys {
    metadata: String,
    fetched: Instant,
    keys: Vec<Value>,
}

static KEYS: Mutex<Vec<Keys>> = Mutex::new(Vec::new());

/// What an activity's token is checked against.
pub struct Expect<'e> {
    /// Where the Bot Framework's OpenID metadata is.
    pub metadata: &'e str,
    /// This bot's app id, which the token must be for.
    pub app_id: &'e str,
    /// The activity's `serviceUrl`.
    pub service_url: &'e str,
    /// The activity's `channelId`, such as `msteams`.
    pub channel: &'e str,
}

/// Why a token was refused, as the audit log says it.
pub type Why = &'static str;

/// The metadata and its keys are only read from the Bot Framework's own host, or from this machine where local
/// services are allowed, compared exactly.
fn get_json(url: &str) -> Result<Value, Why> {
    if !sepia_gateway::hosts::allowed(url, super::OPENID_HOSTS) {
        return Err("keys_not_the_bot_frameworks");
    }
    let agent: ureq::Agent = ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(10))).http_status_as_error(false).build().into();
    let mut response = agent.get(url).call().map_err(|_| "keys_unreachable")?;
    if !(200..300).contains(&response.status().as_u16()) {
        return Err("keys_unreachable");
    }
    response.body_mut().read_to_string().ok().and_then(|t| serde_json::from_str(&t).ok()).ok_or("keys_unreadable")
}

/// The keys the metadata names, fetched now.
fn fetch(metadata: &str) -> Result<Vec<Value>, Why> {
    let meta = get_json(metadata)?;
    let jwks = meta["jwks_uri"].as_str().ok_or("keys_unreadable")?;
    let keys = get_json(jwks)?;
    Ok(keys["keys"].as_array().cloned().unwrap_or_default())
}

/// The key with this `kid`, from what's kept, or fetched if it's old or this key hasn't been seen.
fn key(metadata: &str, kid: &str) -> Result<Option<Value>, Why> {
    let find = |keys: &[Value]| keys.iter().find(|k| k["kid"].as_str() == Some(kid)).cloned();
    let mut kept = KEYS.lock().unwrap_or_else(|p| p.into_inner());
    let entry = kept.iter().position(|k| k.metadata == metadata);
    if let Some(i) = entry {
        let fresh = kept[i].fetched.elapsed() < KEEP_KEYS;
        if fresh && let Some(found) = find(&kept[i].keys) {
            return Ok(Some(found));
        }
        if fresh && kept[i].fetched.elapsed() < REFETCH_AT_MOST_EVERY {
            return Ok(None);
        }
    }
    let keys = fetch(metadata)?;
    let found = find(&keys);
    let fetched = Keys { metadata: metadata.to_string(), fetched: Instant::now(), keys };
    match entry {
        Some(i) => kept[i] = fetched,
        None => kept.push(fetched),
    }
    Ok(found)
}

/// Checks an activity's `Authorization` header. `Ok` only if it's the Bot Framework's, for this bot and this activity.
pub fn verify(authorization: &str, expect: &Expect<'_>) -> Result<(), Why> {
    let Some(token) = authorization.strip_prefix("Bearer ").map(str::trim).filter(|t| !t.is_empty()) else {
        return Err("no_token");
    };
    let header = jsonwebtoken::decode_header(token).map_err(|_| "bad_token")?;
    if header.alg != Algorithm::RS256 {
        return Err("bad_token");
    }
    let kid = header.kid.ok_or("bad_token")?;
    let jwk = key(expect.metadata, &kid)?.ok_or("unknown_key")?;
    if let Some(endorsed) = jwk["endorsements"].as_array()
        && !endorsed.iter().any(|c| c.as_str() == Some(expect.channel))
    {
        return Err("not_endorsed");
    }
    let (Some(n), Some(e)) = (jwk["n"].as_str(), jwk["e"].as_str()) else { return Err("unknown_key") };
    let decoding = DecodingKey::from_rsa_components(n, e).map_err(|_| "unknown_key")?;
    let mut validation = Validation::new(Algorithm::RS256);
    validation.set_audience(&[expect.app_id]);
    validation.set_issuer(&[ISSUER]);
    validation.set_required_spec_claims(&["exp", "iss", "aud"]);
    validation.leeway = SKEW_SECONDS;
    validation.validate_nbf = true;
    let claims = jsonwebtoken::decode::<Value>(token, &decoding, &validation)
        .map_err(|e| match e.kind() {
            ErrorKind::ExpiredSignature => "expired",
            ErrorKind::ImmatureSignature => "not_yet_valid",
            ErrorKind::InvalidIssuer => "wrong_issuer",
            ErrorKind::InvalidAudience => "wrong_audience",
            ErrorKind::InvalidSignature => "bad_signature",
            _ => "bad_token",
        })?
        .claims;
    let service_url = claims["serviceurl"].as_str().or(claims["serviceUrl"].as_str()).unwrap_or_default();
    if service_url.trim_end_matches('/') != expect.service_url.trim_end_matches('/') || service_url.is_empty() {
        return Err("wrong_service_url");
    }
    Ok(())
}
