//! Signing in with the firm's own identity provider, over OpenID Connect: the authorization code flow with PKCE. Sepia
//! sends the browser to the provider, and when it comes back with a code, swaps that for an ID token, checks the token's
//! signature against the provider's published keys, its issuer, audience, expiry and nonce, and signs in the person it
//! names. Only a person who already has an account here, linked by a manager to who they are at the provider, can sign
//! in this way: a provider can't make accounts or name one by its sign-in name here, and a disabled account stays out.
//! Password sign-in keeps working beside it. A token's `groups` claim, if it has one, is kept and applied as the
//! directory says (see `directory`): losing a group ends the person's other access at once, and lowers them.
//!
//! A sign-in can only be finished in the browser that started it. Starting one gives that browser a short-lived cookie
//! holding a hash of the sign-in's state and nonce, and finishing needs it, so someone can't send another person the
//! link to finish a sign-in they started themselves and have that person signed in as them.

use crate::engine::Engine;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::time::Duration;

/// How long someone has at the provider before the sign-in they started runs out.
const MINUTES_TO_FINISH: i32 = 10;

/// What a claim may name the person by.
const CLAIMS: [&str; 3] = ["email", "preferred_username", "sub"];

#[derive(Debug, Clone)]
pub struct Config {
    /// What the sign-in button says, such as the provider's name.
    pub name: String,
    pub issuer: String,
    pub client_id: String,
    /// The variable holding the client's secret, where Sepia runs. A public client has none.
    pub secret_env: Option<String>,
    /// Which claim names the person: matched to an account's external id, which a manager links in Settings.
    pub claim: String,
    /// Sepia's own address, as the provider sends the browser back to it.
    pub redirect: String,
    /// Which of Settings' sign-in tiles set it up: `entra`, `okta`, `google` or `oidc`.
    pub provider: String,
}

/// The slot a sign-in's client secret is sealed in when it's pasted in Settings.
pub const SECRET_SLOT: &str = "SEPIA_KEY_SIGN_IN_SECRET";

/// The one use a sign-in's sealed secret opens for: the provider it was given for, by its issuer's host.
pub fn sign_in_use(issuer: &str) -> String {
    format!("sign_in:{}", sepia_gateway::hosts::parse(issuer).map(|a| a.host).unwrap_or_default())
}

fn https_or_local(url: &str) -> bool {
    crate::channels::sepia_address(url)
}

/// The sign-in set up in settings, if there is one.
pub fn config(client: &mut postgres::Client) -> Option<Config> {
    let row = client.query_opt("SELECT value FROM sepia.settings WHERE key = 'oidc'", &[]).ok().flatten()?;
    let v: Value = row.get(0);
    Some(Config {
        name: v["name"].as_str()?.to_string(),
        issuer: v["issuer"].as_str()?.to_string(),
        client_id: v["client_id"].as_str()?.to_string(),
        secret_env: v["secret_env"].as_str().filter(|s| !s.is_empty()).map(str::to_string),
        claim: v["claim"].as_str().unwrap_or("email").to_string(),
        redirect: v["redirect"].as_str()?.trim_end_matches('/').to_string(),
        provider: v["provider"].as_str().unwrap_or("oidc").to_string(),
    })
}

/// Sets up sign-in with a provider, or removes it with `null`. The secret itself is never stored, only where it is.
pub fn set_config(client: &mut postgres::Client, value: &Value) -> Result<Value, String> {
    if value.is_null() {
        client.execute("DELETE FROM sepia.settings WHERE key = 'oidc'", &[]).map_err(|e| e.to_string())?;
        return Ok(json!({ "sign_in": null }));
    }
    let text = |k: &str| value[k].as_str().map(str::trim).unwrap_or_default().to_string();
    let (issuer, client_id, redirect, claim) = (text("issuer").trim_end_matches('/').to_string(), text("client_id"), text("redirect"), text("claim"));
    let claim = if claim.is_empty() { "email".to_string() } else { claim };
    if !https_or_local(&issuer) || !https_or_local(&redirect) {
        return Err("The provider and Sepia's own address need https, unless they're on this machine.".to_string());
    }
    if client_id.is_empty() {
        return Err("Give the client id the provider made for Sepia.".to_string());
    }
    if !CLAIMS.contains(&claim.as_str()) {
        return Err(format!("The person is named by one of: {}.", CLAIMS.join(", ")));
    }
    if !text("secret_env").is_empty() && !sepia_gateway::keys::may_read(&text("secret_env")) {
        return Err(sepia_gateway::keys::why_not("secret_env", "SEPIA_KEY_OIDC_SECRET"));
    }
    let name = if text("name").is_empty() { "your company account".to_string() } else { text("name") };
    let provider = if ["entra", "okta", "google"].contains(&text("provider").as_str()) { text("provider") } else { "oidc".to_string() };
    let stored = json!({ "name": name, "issuer": issuer, "client_id": client_id, "secret_env": text("secret_env"), "claim": claim, "redirect": redirect.trim_end_matches('/'), "provider": provider });
    client
        .execute("INSERT INTO sepia.settings (key, value) VALUES ('oidc', $1) ON CONFLICT (key) DO UPDATE SET value = EXCLUDED.value", &[&stored])
        .map_err(|e| e.to_string())?;
    Ok(json!({ "sign_in": stored }))
}

/// What the sign-in screen offers, for anyone, signed in or not: the provider's name, and nothing more.
pub fn options(client: &mut postgres::Client) -> Value {
    json!({ "password": true, "oidc": config(client).map(|c| json!({ "name": c.name })) })
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(15))).http_status_as_error(false).build().into()
}

fn get_json(url: &str) -> Result<Value, String> {
    let mut response = agent().get(url).call().map_err(|e| format!("The provider can't be reached: {e}"))?;
    let status = response.status().as_u16();
    let body = response.body_mut().read_to_string().unwrap_or_default();
    if !(200..300).contains(&status) {
        return Err(format!("The provider answered {status}."));
    }
    serde_json::from_str(&body).map_err(|_| "The provider's answer couldn't be read.".to_string())
}

/// The provider's own description of itself, which has to name the issuer Sepia was set up with.
fn discover(config: &Config) -> Result<Value, String> {
    let meta = get_json(&format!("{}/.well-known/openid-configuration", config.issuer))?;
    if meta["issuer"].as_str().map(|i| i.trim_end_matches('/')) != Some(config.issuer.as_str()) {
        return Err("The provider says it's a different issuer from the one set up.".to_string());
    }
    Ok(meta)
}

pub(crate) fn random(bytes: usize) -> Result<String, String> {
    let mut buffer = vec![0u8; bytes];
    getrandom::fill(&mut buffer).map_err(|e| e.to_string())?;
    Ok(base64url(&buffer))
}

pub(crate) fn base64url(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(bytes.len() * 4 / 3 + 2);
    for chunk in bytes.chunks(3) {
        let n = (u32::from(chunk[0]) << 16) | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8) | u32::from(*chunk.get(2).unwrap_or(&0));
        let take = chunk.len() + 1;
        for i in 0..take {
            out.push(ALPHABET[((n >> (18 - 6 * i)) & 63) as usize] as char);
        }
    }
    out
}

fn encoded(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

pub fn decoded(text: &str) -> String {
    let bytes = text.replace('+', " ").into_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |b: u8| (b as char).to_digit(16);
        match (bytes[i], bytes.get(i + 1).copied().and_then(hex), bytes.get(i + 2).copied().and_then(hex)) {
            (b'%', Some(h), Some(l)) => {
                out.push((h * 16 + l) as u8);
                i += 3;
            }
            (b, _, _) => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// What the store failing is shown as. Why it failed goes to the server's log, not to whoever is signing in.
fn store_failed(e: postgres::Error) -> String {
    eprintln!("sepia: the store failed during a sign-in with the identity provider: {e}");
    "Sepia couldn't reach its store, so you aren't signed in. Try again in a minute. If it goes on, whoever runs Sepia should check the store is running.".to_string()
}

/// What the browser that starts a sign-in keeps, to show it's the one finishing it: a hash of the state and nonce.
pub fn binding(state: &str, nonce: &str) -> String {
    Sha256::digest(format!("{state}.{nonce}").as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

/// Whether two strings are the same, taking as long whichever byte differs.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |diff, (x, y)| diff | (x ^ y)) == 0
}

fn callback(config: &Config) -> String {
    format!("{}/api/sign-in/oidc/callback", config.redirect)
}

/// Starts a sign-in: remembers what's needed to finish it, and gives the provider's address to send the browser to,
/// and what that browser keeps in a cookie so only it can finish the sign-in (see `binding`).
pub fn start(engine: &mut Engine<'_>) -> Result<(String, String), String> {
    let config = config(&mut engine.client).ok_or("Sign-in with a provider isn't set up.")?;
    let meta = discover(&config)?;
    let authorize = meta["authorization_endpoint"].as_str().ok_or("The provider doesn't say where to sign in.")?;
    let (state, verifier, nonce) = (random(24)?, random(48)?, random(24)?);
    let challenge = base64url(&Sha256::digest(verifier.as_bytes()));
    engine
        .client
        .batch_execute(&format!("DELETE FROM sepia.oidc_pending WHERE created_at < now() - interval '{MINUTES_TO_FINISH} minutes'"))
        .map_err(store_failed)?;
    engine
        .client
        .execute("INSERT INTO sepia.oidc_pending (state, verifier, nonce) VALUES ($1, $2, $3)", &[&state, &verifier, &nonce])
        .map_err(store_failed)?;
    let separator = if authorize.contains('?') { '&' } else { '?' };
    let location = format!(
        "{authorize}{separator}response_type=code&client_id={}&redirect_uri={}&scope={}&state={state}&nonce={nonce}&code_challenge={challenge}&code_challenge_method=S256",
        encoded(&config.client_id),
        encoded(&callback(&config)),
        encoded("openid email profile"),
    );
    Ok((location, binding(&state, &nonce)))
}

/// How long the browser keeps what shows it started a sign-in, in seconds.
pub const BINDING_SECONDS: i32 = MINUTES_TO_FINISH * 60;

/// Finishes a sign-in from the provider's answer, in the browser that started it, which sends back the `binding` it
/// was given. Gives the person it names, and a login for them.
pub fn finish(engine: &mut Engine<'_>, query: &str, kept: Option<&str>) -> Result<(String, String), String> {
    let config = config(&mut engine.client).ok_or("Sign-in with a provider isn't set up.")?;
    let params: Vec<(String, String)> = query.split('&').filter_map(|p| p.split_once('=')).map(|(k, v)| (decoded(k), decoded(v))).collect();
    let param = |k: &str| params.iter().find(|(name, _)| name == k).map(|(_, v)| v.clone());
    if let Some(error) = param("error") {
        return Err(format!("The provider said no: {error}."));
    }
    let (code, state) = (param("code").ok_or("The provider gave no code.")?, param("state").ok_or("The provider gave no state.")?);
    // Each sign-in can be finished once, and only soon after it started.
    let pending = engine
        .client
        .query_opt(
            &format!("DELETE FROM sepia.oidc_pending WHERE state = $1 AND created_at > now() - interval '{MINUTES_TO_FINISH} minutes' RETURNING verifier, nonce"),
            &[&state],
        )
        .map_err(store_failed)?
        .ok_or("This sign-in ran out, or was already used. Start again.")?;
    let (verifier, nonce): (String, String) = (pending.get(0), pending.get(1));
    // Only the browser that started this sign-in may finish it. The sign-in is used up either way.
    if !kept.is_some_and(|kept| same(kept, &binding(&state, &nonce))) {
        return Err("This sign-in was started in another browser, so it can't be finished here. Start again from this browser.".to_string());
    }
    let meta = discover(&config)?;
    let token_url = meta["token_endpoint"].as_str().ok_or("The provider doesn't say where to get a token.")?;
    let mut form = vec![
        ("grant_type", "authorization_code".to_string()),
        ("code", code),
        ("redirect_uri", callback(&config)),
        ("client_id", config.client_id.clone()),
        ("code_verifier", verifier),
    ];
    if let Some(name) = &config.secret_env {
        // Only a variable named SEPIA_KEY_* is read, checked here too, for a setting saved before the rule. Its value
        // wins; otherwise it's the secret pasted in Settings, sealed for this provider alone.
        sepia_gateway::keys::read(name)?;
        let secret = sepia_gateway::keys::secret(&mut engine.client, name, &sign_in_use(&config.issuer))
            .ok_or_else(|| format!("The sign-in's client secret isn't set. Paste it again in Settings, Sign-in, or set {name} where Sepia runs."))?;
        form.push(("client_secret", secret));
    }
    let body: String = form.iter().map(|(k, v)| format!("{k}={}", encoded(v))).collect::<Vec<_>>().join("&");
    let mut response = agent()
        .post(token_url)
        .header("Content-Type", "application/x-www-form-urlencoded")
        .send(&body)
        .map_err(|e| format!("The provider can't be reached: {e}"))?;
    let status = response.status().as_u16();
    let answer: Value = serde_json::from_str(&response.body_mut().read_to_string().unwrap_or_default()).unwrap_or(Value::Null);
    if !(200..300).contains(&status) {
        return Err(format!("The provider wouldn't give a token: {}.", answer["error"].as_str().unwrap_or("no reason")));
    }
    let id_token = answer["id_token"].as_str().ok_or("The provider gave no ID token.")?;

    // The token is only believed once its signature checks out against the provider's own keys.
    let header = jsonwebtoken::decode_header(id_token).map_err(|_| "The ID token can't be read.".to_string())?;
    let keys = get_json(meta["jwks_uri"].as_str().ok_or("The provider doesn't publish its keys.")?)?;
    let jwk: jsonwebtoken::jwk::Jwk = keys["keys"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|k| header.kid.is_none() || k["kid"].as_str() == header.kid.as_deref())
        .cloned()
        .and_then(|k| serde_json::from_value(k).ok())
        .ok_or("The provider's keys don't include the one that signed this token.")?;
    let key = jsonwebtoken::DecodingKey::from_jwk(&jwk).map_err(|_| "The provider's key can't be used.".to_string())?;
    if !matches!(header.alg, jsonwebtoken::Algorithm::RS256 | jsonwebtoken::Algorithm::RS384 | jsonwebtoken::Algorithm::RS512 | jsonwebtoken::Algorithm::ES256 | jsonwebtoken::Algorithm::ES384) {
        return Err("The ID token is signed in a way Sepia doesn't accept.".to_string());
    }
    let mut validation = jsonwebtoken::Validation::new(header.alg);
    validation.set_audience(&[&config.client_id]);
    validation.set_issuer(&[&config.issuer, &format!("{}/", config.issuer)]);
    let claims = jsonwebtoken::decode::<Value>(id_token, &key, &validation).map_err(|e| format!("The ID token doesn't check out: {e}."))?.claims;
    if claims["nonce"].as_str() != Some(nonce.as_str()) {
        return Err("The ID token wasn't made for this sign-in.".to_string());
    }
    // An email address only names someone once the provider says it has checked they own it.
    if config.claim == "email" && claims["email_verified"] != true {
        return Err("The provider doesn't say it has verified this email address, so it can't be used to sign in. Ask a manager to name people by `sub` instead.".to_string());
    }
    let named = claims[&config.claim].as_str().ok_or(format!("The ID token doesn't say {}.", config.claim))?.to_string();
    // Only an account a manager has linked to this person at the provider. A sign-in name here is never matched, or a
    // provider's username that happened to equal it would sign in as that account.
    let found = engine
        .client
        .query("SELECT id FROM sepia.actors WHERE kind = 'person' AND disabled_at IS NULL AND external_id = $1", &[&named])
        .map_err(store_failed)?;
    let [account] = found.as_slice() else {
        return Err("No account here is linked to this person. Ask a manager to link them in Settings, under People and accounts.".to_string());
    };
    let id: String = account.get(0);
    // The groups the token names, if it names any: a group lost since the last sign-in ends every other sign-in,
    // token and stream the person has before this one starts, and their groups decide their clearance from here.
    let groups: Option<Vec<String>> = claims["groups"].as_array().map(|g| g.iter().filter_map(Value::as_str).map(str::to_string).collect());
    crate::directory::signed_in_with_groups(engine, &id, groups).map_err(|why| {
        eprintln!("sepia: a sign-in's groups couldn't be applied, so it was refused: {why}");
        "You couldn't be signed in just now, because your groups couldn't be checked. Try again in a minute.".to_string()
    })?;
    let login = crate::actors::start_login(&mut engine.client, &id).map_err(|e| {
        eprintln!("sepia: a sign-in with the identity provider couldn't start a login: {e}");
        "You couldn't be signed in just now. Try again in a minute.".to_string()
    })?;
    Ok((id, login))
}

#[cfg(test)]
mod tests {
    use super::https_or_local;

    #[test]
    fn its_address_is_https_or_this_machine_exactly() {
        for url in ["https://sepia.example", "http://localhost:8787", "http://127.0.0.1:8787/x"] {
            assert!(https_or_local(url), "{url}");
        }
        for url in ["http://localhost.evil.example", "http://127.0.0.1.evil.example", "http://sepia.example", "ftp://sepia.example"] {
            assert!(!https_or_local(url), "{url}");
        }
    }
}
