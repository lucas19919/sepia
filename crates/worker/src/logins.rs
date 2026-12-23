//! Opening a login sealed in Build's Connect, as a connector starts. The login is handed to the
//! connector the way `SEPIA_SOURCE_<SOURCE>_DSN` is, as that variable on the connector's own process, and only when the
//! variable isn't set where Sepia runs, because the variable wins. It's never written anywhere, printed or logged, and
//! a login that can't be opened says so without saying anything about it.

use sepia_gateway::hosts::{self, Peer};
use sepia_gateway::sealed::{self, Key, Sealed};
use std::sync::OnceLock;

/// The store this run of the worker uses, when it was given one with `--store` rather than `SEPIA_STORE`.
static STORE: OnceLock<String> = OnceLock::new();

/// Names the store the worker was given, so a connector it starts can be given its sealed login.
pub fn use_store(store: &str) {
    let _ = STORE.set(store.to_string());
}

fn store() -> Option<String> {
    STORE.get().cloned().or_else(|| std::env::var("SEPIA_STORE").ok()).filter(|s| !s.is_empty())
}

/// What became of looking for a source's sealed login.
pub enum Opened {
    Login(String),
    /// There's none.
    None,
    /// There's one, but it doesn't open with the key set here, or there's no key.
    Closed,
}

/// The login sealed for a source, if there is one and it opens with `SEPIA_SECRETS_KEY`.
pub fn open(source: &str) -> Opened {
    let Some(store) = store() else { return Opened::None };
    let Ok(mut client) = postgres::Client::connect(&store, postgres::NoTls) else { return Opened::None };
    let row = client.query_opt("SELECT connector, key_id, nonce, sealed FROM sepia.source_logins WHERE source = $1", &[&source]);
    let Ok(Some(row)) = row else { return Opened::None };
    let Ok(key) = Key::from_env() else { return Opened::Closed };
    let connector: String = row.get(0);
    let sealed = Sealed { key_id: row.get(1), nonce: row.get(2), sealed: row.get(3) };
    match key.open(&sealed::source_login(source, &connector), &sealed) {
        Some(login) => Opened::Login(login),
        None => Opened::Closed,
    }
}

/// The private host an admin pinned for a source, which its connector alone may reach in production.
pub fn peer(source: &str) -> Option<Peer> {
    let store = store()?;
    let mut client = postgres::Client::connect(&store, postgres::NoTls).ok()?;
    let row = client.query_opt("SELECT host, port FROM sepia.private_peers WHERE source = $1", &[&source]).ok().flatten()?;
    let port: i32 = row.get(1);
    Some(Peer { host: row.get(0), port: u16::try_from(port).ok()? })
}

/// The variables a connector for this source is started with: its sealed login, unless its variable is set here, which
/// the connector inherits instead; and `SEPIA_PRIVATE_PEER`, the private host pinned for this source alone, or empty,
/// so a value set where the worker runs never reaches every source.
pub fn env_for(source: &str) -> Vec<(String, String)> {
    let mut out = vec![(hosts::PRIVATE_PEER.to_string(), peer(source).map(|p| p.written()).unwrap_or_default())];
    let env = crate::source::dsn_env(source);
    if std::env::var_os(&env).is_some_and(|v| !v.is_empty()) {
        return out;
    }
    if let Opened::Login(login) = open(source) {
        out.push((env, login));
    }
    out
}

/// Keeps a refresh token a source's system rotated as its connector signed in: the source's sealed
/// login with its `refresh_token` replaced, sealed again under `SEPIA_SECRETS_KEY`. Only the token changes, so a rotation
/// can't point the login at another host. The token is never printed, logged or put in what this says: when it can't be
/// kept, the reason says why and how to fix it, and the system's old token may stop working.
pub fn keep_rotated(source: &str, token: &str) -> Result<(), String> {
    let env = crate::source::dsn_env(source);
    if std::env::var_os(&env).is_some_and(|v| !v.is_empty()) {
        return Err(format!("The system gave a new refresh token, and Sepia can't change {env}. Set it to a new login, or remove it and give the login in Build's Connect, where Sepia keeps it sealed."));
    }
    if token.is_empty() || token.len() > 4096 || !token.bytes().all(|b| b.is_ascii_graphic()) {
        return Err("The system gave a refresh token that isn't one, so it wasn't kept. Sign in again in Build's Connect.".to_string());
    }
    let fail = |what: &str| format!("The system gave a new refresh token, and it couldn't be kept: {what}. Sign in again in Build's Connect.");
    let store = store().ok_or_else(|| fail("the worker has no store"))?;
    let mut client = postgres::Client::connect(&store, postgres::NoTls).map_err(|_| fail("the store couldn't be reached"))?;
    let key = Key::from_env().map_err(|why| fail(why.message()))?;
    let mut txn = client.transaction().map_err(|_| fail("the store couldn't be reached"))?;
    let row = txn
        .query_opt("SELECT connector, key_id, nonce, sealed FROM sepia.source_logins WHERE source = $1 FOR UPDATE", &[&source])
        .map_err(|_| fail("the store couldn't be read"))?
        .ok_or_else(|| fail("there's no login sealed for this source"))?;
    let connector: String = row.get(0);
    let what = sealed::source_login(source, &connector);
    let login = key.open(&what, &Sealed { key_id: row.get(1), nonce: row.get(2), sealed: row.get(3) }).ok_or_else(|| fail("its login doesn't open with the key set here"))?;
    let renewed = with_refresh_token(&login, token).ok_or_else(|| fail("its login holds no refresh token to replace"))?;
    let sealed = key.seal(&what, &renewed).map_err(|_| fail("it couldn't be sealed"))?;
    txn.execute("UPDATE sepia.source_logins SET key_id = $2, nonce = $3, sealed = $4 WHERE source = $1", &[&source, &sealed.key_id, &sealed.nonce, &sealed.sealed])
        .map_err(|_| fail("the store couldn't be written"))?;
    txn.commit().map_err(|_| fail("the store couldn't be written"))
}

/// A login with its `refresh_token` replaced, and everything else as it was, or none if it holds no refresh token.
pub fn with_refresh_token(login: &str, token: &str) -> Option<String> {
    let (head, rest) = login.split_once('?')?;
    let (query, fragment) = match rest.split_once('#') {
        Some((q, f)) => (q, Some(f)),
        None => (rest, None),
    };
    let encoded: String = token
        .bytes()
        .map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") })
        .collect();
    let mut found = false;
    let parts: Vec<String> = query
        .split('&')
        .map(|part| {
            if part.split('=').next() == Some("refresh_token") {
                found = true;
                format!("refresh_token={encoded}")
            } else {
                part.to_string()
            }
        })
        .collect();
    found.then(|| format!("{head}?{}{}", parts.join("&"), fragment.map(|f| format!("#{f}")).unwrap_or_default()))
}

#[cfg(test)]
mod tests {
    use super::with_refresh_token;

    #[test]
    fn only_the_refresh_token_changes() {
        let login = "https://acme.my.salesforce.com?refresh_token=old&client_id=a&client_secret=b";
        assert_eq!(with_refresh_token(login, "new/+=").unwrap(), "https://acme.my.salesforce.com?refresh_token=new%2F%2B%3D&client_id=a&client_secret=b");
        assert_eq!(with_refresh_token("m365s://graph.microsoft.com?from=a%40b.c&refresh_token=x", "y").unwrap(), "m365s://graph.microsoft.com?from=a%40b.c&refresh_token=y");
        assert!(with_refresh_token("https://x.example?access_token=t", "y").is_none());
        assert!(with_refresh_token("https://x.example", "y").is_none());
    }
}
