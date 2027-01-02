//! Logins given in Build's Connect, kept only sealed under `SEPIA_SECRETS_KEY`. Nothing here returns one and the engine
//! never opens one: the worker does, as it starts a connector. `SEPIA_SOURCE_<SOURCE>_DSN` wins when it's set. The
//! audit log gets the source's name and connector, never a field of the login.

use crate::manager::{self, Worker};
use crate::{Actor, Engine};
use sepia_gateway::sealed::{self, Key};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// The folder a files source chosen in the browser has to be inside. Without it, a folder only comes from the variable.
const FILES_ROOT: &str = "SEPIA_FILES_ROOT";

/// The most characters a typed field may hold.
const LONGEST_FIELD: usize = 2000;

pub(crate) fn no(code: &str, message: impl Into<String>, fix: impl Into<String>) -> Value {
    json!({ "error": code, "message": message.into(), "fix": fix.into() })
}

/// Whether a source has a sealed login.
pub fn is_sealed(client: &mut postgres::Client, name: &str) -> bool {
    client.query_opt("SELECT 1 FROM sepia.source_logins WHERE source = $1", &[&name]).ok().flatten().is_some()
}

/// How a source's login is given, if it is: its variable where Sepia runs, which wins, or sealed here with a key that's
/// set. Never what it is.
pub fn given(client: &mut postgres::Client, name: &str) -> Option<&'static str> {
    if crate::sources::login_set(name) {
        Some("env")
    } else if Key::is_set() && is_sealed(client, name) {
        Some("sealed")
    } else {
        None
    }
}

/// A source's login as its line shows it: the variable that would hold it, whether it's set or sealed, and which wins.
/// A sealed one says how it was given: typed, a preset such as `webdav` or `google_drive`, or signed in with the
/// system. Never what it is.
pub fn line(client: &mut postgres::Client, name: &str) -> Value {
    let how: Option<String> = client.query_opt("SELECT how FROM sepia.source_logins WHERE source = $1", &[&name]).ok().flatten().map(|r| r.get(0));
    let sealed = how.is_some();
    let from = given(client, name);
    json!({ "env": crate::sources::dsn_env(name), "set": from.is_some(), "sealed": sealed, "from": from, "how": how })
}

/// What Connect can offer here: sealing logins, and choosing a folder. Which systems sign people in themselves is on
/// each system's own entry (`crate::signing_in::offered`).
pub fn offered() -> Value {
    json!({ "sealing": Key::is_set(), "files": files_root().is_some() })
}

/// What goes on the record of a step with a login: which source and connector, never a field of the login.
pub fn on_record(body: &Value) -> Value {
    let mut out = json!({ "name": body["name"], "connector": body["connector"] });
    if let Some(preset) = body.get("preset") {
        out["preset"] = preset.clone();
    }
    if body.get("login").is_some() {
        out["login"] = json!("given, sealed, not kept here");
    }
    out
}

/// Percent-encodes everything but what an address keeps as it is.
pub(crate) fn encoded(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// One typed field, trimmed, or a refusal naming the field and never its value.
fn field<'v>(login: &'v Value, name: &str, label: &str) -> Result<&'v str, Value> {
    let text = login[name].as_str().map(str::trim).unwrap_or_default();
    if text.is_empty() {
        return Err(no("missing_field", format!("Fill in {label}."), format!("Give {label}, then check again.")));
    }
    if text.len() > LONGEST_FIELD || text.chars().any(char::is_control) {
        return Err(no("bad_field", format!("{label} holds characters it can't."), format!("Check {label} was copied whole, and on one line.")));
    }
    Ok(text)
}

/// A system's address as a connector takes it, `scheme://host[:port]`: https, or http only to this machine when the
/// operator allows local services. `hosts` limits it to a vendor's own, by suffix.
pub(crate) fn address(text: &str, label: &str, hosts: Option<&[&str]>) -> Result<String, Value> {
    let text = if text.contains("://") { text.to_string() } else { format!("https://{text}") };
    let Some(parsed) = sepia_gateway::hosts::parse(&text) else {
        return Err(no("bad_address", format!("{label} isn't an address Sepia can use."), format!("Give {label} as https://host, with no name or password in it.")));
    };
    let local = sepia_gateway::hosts::is_local(&parsed.host) && sepia_gateway::hosts::local_allowed();
    if !parsed.https && !local {
        return Err(no("needs_https", format!("{label} has to start with https://."), "A login only goes over TLS, unless the system is on this machine."));
    }
    if let Some(hosts) = hosts
        && !local
        && (parsed.port.is_some() || !hosts.iter().any(|h| parsed.host == h.trim_start_matches('.') || parsed.host.ends_with(h)))
    {
        return Err(no("not_its_host", format!("{label} isn't one of the system's own addresses."), format!("Use an address ending in {}.", hosts.join(" or "))));
    }
    let port = parsed.port.map(|p| format!(":{p}")).unwrap_or_default();
    Ok(format!("{}://{}{port}", if parsed.https { "https" } else { "http" }, parsed.host))
}

const GOOGLE_API_HOSTS: [&str; 1] = [".googleapis.com"];
const MS_GRAPH_HOSTS: [&str; 1] = [".microsoft.com"];

/// An address that keeps its path (such as a WebDAV folder URL), with the same TLS and host checks as `address`.
fn address_with_path(text: &str, label: &str, hosts: Option<&[&str]>) -> Result<String, Value> {
    let base = address(text, label, hosts)?;
    let full = if text.contains("://") { text.to_string() } else { format!("https://{text}") };
    let after_scheme = full.split_once("://").map(|(_, rest)| rest).unwrap_or("");
    let path_part = after_scheme.split_once('/').map(|(_, p)| p.split(['?', '#']).next().unwrap_or("")).unwrap_or("").trim_matches('/');
    if path_part.split('/').any(|part| part == "." || part == "..") || path_part.contains('\\') || path_part.chars().any(char::is_control) {
        return Err(no("bad_address", format!("{label} has a path Sepia can't use."), format!("Give {label} as https://host/path, without `..`.")));
    }
    if path_part.is_empty() {
        Ok(base)
    } else {
        Ok(format!("{base}/{}", path_part.split('/').filter(|s| !s.is_empty()).map(encoded).collect::<Vec<_>>().join("/")))
    }
}

/// The folder a files source may read in the browser's own words: inside `SEPIA_FILES_ROOT`, as it is on disk.
fn folder(text: &str) -> Result<String, Value> {
    let Some(root) = files_root() else {
        return Err(no("no_files_root", "A folder can't be chosen here yet.", format!("Set {FILES_ROOT} where Sepia runs to the folder that holds the files a source may read, and restart Sepia.")));
    };
    let given = Path::new(text);
    let path = if given.is_absolute() { given.to_path_buf() } else { root.join(given) };
    match std::fs::canonicalize(&path) {
        Ok(found) if found.starts_with(&root) && found.is_dir() => Ok(found.display().to_string()),
        Ok(_) => Err(no("outside_files_root", "That folder isn't one a source may read.", format!("Choose a folder inside {FILES_ROOT}."))),
        Err(_) => Err(no("no_folder", "That folder isn't there.", format!("Choose a folder inside {FILES_ROOT} that Sepia may read."))),
    }
}

fn files_root() -> Option<PathBuf> {
    std::env::var_os(FILES_ROOT).filter(|v| !v.is_empty()).and_then(|v| std::fs::canonicalize(v).ok()).filter(|p| p.is_dir())
}

/// A host part of a database address: a name or address, with a port if it has one.
fn plain_host(text: &str) -> bool {
    text.len() <= 255 && text.chars().all(|c| c.is_ascii_alphanumeric() || ".-_:[]".contains(c))
}

/// A MySQL or SQL Server database's host, as `host` or `host:port`, checked as its connector checks it before a login
/// goes there: never a cloud's metadata service or an address no database has, by name, address or what the name
/// resolves to, and this machine only when local services are allowed. A firm's private network is where a database
/// usually is, so it's allowed. Nothing in a refusal quotes what was typed.
fn database_host(text: &str, default_port: u16) -> Result<String, Value> {
    let fix = "Give the database's host, such as db.example.com or db.example.com:3306.";
    if !plain_host(text) || text.starts_with('[') {
        return Err(no("bad_field", "Host isn't a host name or address.", fix));
    }
    let (host, port) = match text.rsplit_once(':') {
        Some((host, port)) if !host.contains(':') => (host, port.parse::<u16>().map_err(|_| no("bad_field", "Host has a port that isn't a number.", fix))?),
        _ => (text, default_port),
    };
    let host = host.to_ascii_lowercase();
    if host.is_empty() || host.contains(':') {
        return Err(no("bad_field", "Host isn't a host name or address.", fix));
    }
    if sepia_gateway::hosts::is_off_limits(&host) || sepia_gateway::hosts::resolves_off_limits(&host, port) {
        return Err(no("not_a_database", "Host can't be reached: it's a cloud's metadata service, or an address no database has.", "Give the database's own host on the firm's network or the internet."));
    }
    if (sepia_gateway::hosts::is_local(&host) || host == "::1") && !sepia_gateway::hosts::local_allowed() {
        return Err(no("local_not_allowed", "A database on Sepia's own server needs local services allowed.", "Set SEPIA_ALLOW_LOCAL_SERVICES=1 where Sepia runs, or give the database's host on the network."));
    }
    Ok(if port == default_port { host } else { format!("{host}:{port}") })
}

/// A token or key with nothing in it that one can't hold.
fn plain_secret<'a>(text: &'a str, label: &str) -> Result<&'a str, Value> {
    if text.chars().all(|c| c.is_ascii_alphanumeric() || "-._~+/=".contains(c)) {
        return Ok(text);
    }
    Err(no("bad_field", format!("{label} holds characters it can't."), format!("Paste {label} whole, with no spaces.")))
}

/// HubSpot's one API host, which a HubSpot token may go to.
const HUBSPOT_API: &str = "https://api.hubapi.com";

/// The login a connector takes, from what was typed for it. Nothing in a refusal quotes what was typed.
pub fn compose(connector: &str, preset: Option<&str>, login: &Value) -> Result<String, Value> {
    if !login.is_object() {
        return Err(no("missing_login", "Give the login.", "Fill in the sign-in fields, then check."));
    }
    match (connector, preset) {
        ("postgres", None) => {
            let host = field(login, "host", "Host")?;
            if !plain_host(host) {
                return Err(no("bad_field", "Host isn't a host name or address.", "Give the database's host, such as db.example.com or db.example.com:5432."));
            }
            // Its host is checked as MySQL's is, and the login goes only over TLS unless the database is on this
            // machine, so it's never sent in the clear to whoever answers on the way.
            let (name, port) = match host.strip_prefix('[').and_then(|h| h.split_once(']')) {
                Some((inside, rest)) => (format!("[{}]", inside.to_ascii_lowercase()), rest.strip_prefix(':').and_then(|p| p.parse().ok()).unwrap_or(5432)),
                None => match host.rsplit_once(':') {
                    Some((name, port)) => (name.to_ascii_lowercase(), port.parse().unwrap_or(5432)),
                    None => (host.to_ascii_lowercase(), 5432),
                },
            };
            if sepia_gateway::hosts::is_off_limits(&name) || sepia_gateway::hosts::resolves_off_limits(&name, port) {
                return Err(no("not_a_database", "Host can't be reached: it's a cloud's metadata service, or an address no database has.", "Give the database's own host on the firm's network or the internet."));
            }
            let tls = if sepia_gateway::hosts::is_local(&name) { "" } else { "?sslmode=require" };
            let (database, user, password) = (field(login, "database", "Database")?, field(login, "user", "User")?, field(login, "password", "Password")?);
            Ok(format!("postgresql://{}:{}@{host}/{}{tls}", encoded(user), encoded(password), encoded(database)))
        }
        ("stripe", None) => {
            let key = field(login, "key", "Restricted key")?;
            let test = (key.starts_with("sk_test_") || key.starts_with("rk_test_")) && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
            if !test {
                return Err(no("needs_test_key", "Sepia's Stripe connector only takes a test key.", "Give a key starting sk_test_ or rk_test_."));
            }
            Ok(key.to_string())
        }
        ("salesforce", None) => {
            let base = address(field(login, "address", "Address")?, "Address", Some(&crate::signing_in::SALESFORCE_HOSTS))?;
            Ok(format!("{base}?access_token={}", encoded(field(login, "token", "Access token")?)))
        }
        // A HubSpot private app's token, which only ever goes to api.hubapi.com. An address is only taken for a HubSpot
        // on this machine, as the tests' fake is, when local services are allowed.
        ("hubspot", None) => {
            let base = match login["address"].as_str().map(str::trim).filter(|a| !a.is_empty()) {
                Some(raw) => {
                    let base = address(raw, "Address", Some(&["api.hubapi.com"]))?;
                    let local = sepia_gateway::hosts::parse(&base).is_some_and(|a| sepia_gateway::hosts::is_local(&a.host));
                    if base != HUBSPOT_API && !local {
                        return Err(no("not_its_host", "Address isn't HubSpot's own address.", format!("Leave Address empty, or give {HUBSPOT_API}.")));
                    }
                    base
                }
                None => HUBSPOT_API.to_string(),
            };
            let token = field(login, "token", "Access token")?;
            if !token.chars().all(|c| c.is_ascii_alphanumeric() || "-._~".contains(c)) {
                return Err(no("bad_field", "Access token holds characters a token can't.", "Paste the private app's access token whole, with no spaces."));
            }
            Ok(format!("{base}?token={}", encoded(token)))
        }
        // A Shopify shop's own address, or the one its admin shows, with an app's client ID and secret. A shop that still
        // has an access token of its own gives that as the secret.
        ("shopify", None) => {
            let given = field(login, "address", "Address")?;
            let shop = given.split_once("admin.shopify.com/store/").map(|(_, rest)| format!("{}.myshopify.com", rest.split(['/', '?', '#']).next().unwrap_or_default()));
            let base = address(shop.as_deref().unwrap_or(given), "Address", Some(&[".myshopify.com"]))?;
            let secret = plain_secret(field(login, "secret", "Client secret")?, "Client secret")?;
            if secret.starts_with("shpat_") {
                return Ok(format!("{base}?token={}", encoded(secret)));
            }
            Ok(format!("{base}?client_id={}&client_secret={}", encoded(plain_secret(field(login, "client", "Client ID")?, "Client ID")?), encoded(secret)))
        }
        ("jira", None) => {
            let base = address(field(login, "address", "Address")?, "Address", Some(&[".atlassian.net"]))?;
            let user = field(login, "user", "Email")?;
            if user.contains(':') || user.contains(char::is_whitespace) {
                return Err(no("bad_field", "Email isn't an email address.", "Give the email the API token belongs to."));
            }
            Ok(format!("{base}?user={}&token={}", encoded(user), encoded(plain_secret(field(login, "token", "API token")?, "API token")?)))
        }
        // A Snowflake account, by its identifier, its own address or the one its console shows.
        ("snowflake", None) => {
            let given = field(login, "account", "Account")?;
            let account = match given.split_once("app.snowflake.com/") {
                Some((_, rest)) => rest.split('/').filter(|p| !p.is_empty()).take(2).collect::<Vec<_>>().join("-"),
                None => given.to_string(),
            };
            let named = account.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)) && !account.to_ascii_lowercase().ends_with(".snowflakecomputing.com");
            // An underscore in an account's name is a dash in its address.
            let text = if named { format!("{}.snowflakecomputing.com", account.replace('_', "-")) } else { account };
            let base = address(&text, "Account", Some(&[".snowflakecomputing.com"]))?;
            let (database, warehouse) = (field(login, "database", "Database")?, field(login, "warehouse", "Warehouse")?);
            let role = login["role"].as_str().map(str::trim).filter(|r| !r.is_empty()).map(|r| format!("&role={}", encoded(r))).unwrap_or_default();
            let token = plain_secret(field(login, "token", "Access token")?, "Access token")?;
            Ok(format!("{base}/{}?warehouse={}{role}&token={}", encoded(database), encoded(warehouse), encoded(token)))
        }
        // A MySQL or SQL Server database, as Postgres's is given, with its host checked before anything is sealed.
        ("mysql", None) | ("mssql", None) => {
            let (scheme, default_port) = if connector == "mysql" { ("mysql", 3306) } else { ("mssql", 1433) };
            let host = database_host(field(login, "host", "Host")?, default_port)?;
            let (database, user, password) = (field(login, "database", "Database")?, field(login, "user", "User")?, field(login, "password", "Password")?);
            Ok(format!("{scheme}://{}:{}@{host}/{}", encoded(user), encoded(password), encoded(database)))
        }
        ("rest", None) => {
            let base = address(field(login, "address", "Address")?, "Address", None)?;
            Ok(format!("{base}?key={}", encoded(field(login, "key", "Key")?)))
        }
        ("files", None | Some("opensanctions")) => folder(field(login, "folder", "Folder")?),
        // An outside service an action calls: pinned to the one host in its address, with a bearer token or a
        // secret it signs each call with. An address inside the firm is refused here, before anything is kept.
        ("webhook", None) => {
            let base = address_with_path(field(login, "address", "Address")?, "Address", None)?;
            if let Some(why) = sepia_gateway::hosts::parse(&base).and_then(|a| sepia_gateway::hosts::outside_refused(&a)) {
                return Err(no("not_outside", format!("Address can't be called: {why}."), "Give the service's own https address on the internet."));
            }
            let auth = login["auth"].as_str().map(str::trim).filter(|a| !a.is_empty()).unwrap_or("bearer");
            if !["bearer", "hmac"].contains(&auth) {
                return Err(no("bad_field", "Signing has to be a bearer token or an HMAC signature.", "Choose Bearer token or HMAC signature."));
            }
            let token = field(login, "token", "Token")?;
            if !token.chars().all(|c| c.is_ascii_graphic()) {
                return Err(no("bad_field", "Token holds characters a token can't.", "Paste the token whole, with no spaces."));
            }
            Ok(format!("{base}?auth={auth}&token={}", encoded(token)))
        }
        // WebDAV file store (Nextcloud, Synology, Hetzner Storage Box, ownCloud).
        ("lake", Some("webdav")) => {
            let base = address_with_path(field(login, "address", "Address")?, "Address", None)?;
            let user = field(login, "user", "User")?;
            let password = field(login, "password", "Password")?;
            Ok(format!("{base}?backend=webdav&user={}&password={}", encoded(user), encoded(password)))
        }
        // An SFTP server, such as a firm's NAS: its host and port, the folder Sepia lists, a user and password,
        // and the server's host key, which the connector checks before the password goes anywhere. A private host
        // needs pinning for the source in production, which `give` checks before anything is sealed.
        ("lake", Some("sftp")) => {
            let given = field(login, "host", "Host")?;
            let fix = "Give the server's host, such as nas.example.com or 100.64.0.7:2222.";
            if !plain_host(given) || given.starts_with('[') {
                return Err(no("bad_field", "Host isn't a host name or address.", fix));
            }
            let (host, port) = match given.rsplit_once(':') {
                Some((host, port)) if !host.contains(':') => (host.to_ascii_lowercase(), port.parse::<u16>().ok().filter(|p| *p > 0).ok_or_else(|| no("bad_field", "Host has a port that isn't a number.", fix))?),
                _ => (given.to_ascii_lowercase(), 22),
            };
            if host.is_empty() || host.contains(':') {
                return Err(no("bad_field", "Host isn't a host name or address.", fix));
            }
            if sepia_gateway::hosts::is_off_limits(&host) || sepia_gateway::hosts::resolves_off_limits(&host, port) {
                return Err(no("not_a_lake", "Host can't be reached: it's a cloud's metadata service, or an address no server has.", "Give the server's own host on the firm's network or the internet."));
            }
            if sepia_gateway::hosts::is_local(&host) && !sepia_gateway::hosts::local_allowed() {
                return Err(no("local_not_allowed", "A server on Sepia's own machine needs local services allowed.", "Set SEPIA_ALLOW_LOCAL_SERVICES=1 where Sepia runs, or give the server's host on the network."));
            }
            let (user, password) = (field(login, "user", "User")?, field(login, "password", "Password")?);
            let key = field(login, "host_key", "Host key")?.trim_end_matches('=');
            let plain_key = key.strip_prefix("SHA256:").is_some_and(|k| k.len() == 43 && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '+' || c == '/'));
            if !plain_key {
                return Err(no(
                    "bad_field",
                    "Host key isn't a server's SHA256 fingerprint.",
                    "Give it as SHA256:…, as `ssh-keyscan HOST | ssh-keygen -lf -` or the NAS's SSH settings show it. Check it with whoever runs the server.",
                ));
            }
            let prefix = login["prefix"].as_str().map(|p| p.trim().trim_matches('/')).unwrap_or("");
            if prefix.split('/').any(|part| part == "." || part == "..") || prefix.contains('\\') || prefix.chars().any(char::is_control) {
                return Err(no("bad_field", "Folder isn't a folder on the server.", "Give the folder Sepia lists, such as share/clients, or leave it empty for the user's own."));
            }
            let path = prefix.split('/').filter(|s| !s.is_empty()).map(encoded).collect::<Vec<_>>().join("/");
            let port = if port == 22 { String::new() } else { format!(":{port}") };
            Ok(format!("sftp://{host}{port}/{path}?user={}&password={}&host_key={}", encoded(user), encoded(password), encoded(key)))
        }
        // A drive, with a pasted token. Signing in with Google or Microsoft writes the same login with one that renews
        // itself (`crate::signing_in`).
        ("lake" | "files", Some(drive @ ("google_drive" | "onedrive"))) => {
            let token = field(login, "token", "Access token")?;
            if token.chars().any(|c| c.is_whitespace() || c.is_control()) {
                return Err(no("bad_field", "Access token holds characters a token can't.", "Paste the token whole, with no spaces."));
            }
            drive_login(connector, drive, login, &format!("access_token={}", encoded(token)))
        }
        // An S3-compatible file store: its address, the bucket, and a key that may list, read and change it.
        ("lake", None) => {
            let base = address(field(login, "address", "Address")?, "Address", None)?;
            let bucket = field(login, "bucket", "Bucket")?;
            let plain = (3..=63).contains(&bucket.len()) && bucket.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '.');
            if !plain {
                return Err(no("bad_field", "Bucket isn't a bucket's name.", "Give the bucket's name only, such as acme-share: 3 to 63 lowercase letters, digits, dots or dashes."));
            }
            let prefix = login["prefix"].as_str().map(|p| p.trim_matches('/')).unwrap_or("");
            if prefix.split('/').any(|part| part == "." || part == "..") || prefix.contains('\\') || prefix.chars().any(char::is_control) {
                return Err(no("bad_field", "Folder isn't a folder in the bucket.", "Give the folder Sepia lists, such as share/clients, or leave it empty for the whole bucket."));
            }
            let prefix = if prefix.is_empty() { String::new() } else { format!("/{}", prefix.split('/').map(encoded).collect::<Vec<_>>().join("/")) };
            let mut dsn = format!("{base}/{bucket}{prefix}?key={}&secret={}", encoded(field(login, "key", "Access key")?), encoded(field(login, "secret", "Secret key")?));
            if let Some(region) = login["region"].as_str().filter(|r| !r.is_empty()) {
                dsn.push_str(&format!("&region={}", encoded(region)));
            }
            Ok(dsn)
        }
        _ => Err(no("bad_connector", "This system can't be signed in to here.", "Choose one of the systems on the board.")),
    }
}

/// A drive's login as its connector reads it: where it is, `access`, which signs in to it and is already written as a
/// login's parts, and the folder it's read from. Google Drive's goes only to googleapis.com and OneDrive's or
/// SharePoint's only to microsoft.com, or to a stand-in on this machine when local services are allowed. Sheets are read
/// as tables only from a folder somebody named.
pub(crate) fn drive_login(connector: &str, drive: &str, login: &Value, access: &str) -> Result<String, Value> {
    let given = login["address"].as_str().map(str::trim).filter(|s| !s.is_empty());
    let named = login["folder"].as_str().map(str::trim).unwrap_or_default();
    if drive == "google_drive" {
        let base = match given {
            Some(raw) => address_with_path(raw, "Address", Some(&GOOGLE_API_HOSTS))?,
            None => "https://www.googleapis.com/drive/v3".to_string(),
        };
        if named.is_empty() && connector == "files" {
            return Err(no("missing_field", "Fill in Folder ID.", "Give the ID of the folder the sheets are in: the last part of its address in Google Drive."));
        }
        if named.chars().any(|c| c.is_whitespace() || c.is_control() || c == '/' || c == '\\') {
            return Err(no("bad_field", "Folder ID holds characters an ID can't.", "Give a Google Drive folder ID, or leave it empty for all files."));
        }
        let folder = if named.is_empty() { String::new() } else { format!("&folder={}", encoded(named)) };
        return Ok(format!("{base}?backend=google_drive&{access}{folder}"));
    }
    let base = match given {
        Some(raw) => address_with_path(raw, "Address", Some(&MS_GRAPH_HOSTS))?,
        None => "https://graph.microsoft.com/v1.0".to_string(),
    };
    let mut dsn = format!("{base}?backend=onedrive&{access}");
    if let Some(drive_id) = login["drive_id"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
        if drive_id.chars().any(|c| c.is_whitespace() || c.is_control() || c == '/') {
            return Err(no("bad_field", "Drive ID holds characters an ID can't.", "Give a SharePoint/OneDrive drive ID, or leave it empty for your drive."));
        }
        dsn.push_str(&format!("&drive_id={}", encoded(drive_id)));
    }
    let folder = named.trim_matches('/');
    if folder.split('/').any(|part| part == "." || part == "..") || folder.contains('\\') || folder.chars().any(char::is_control) {
        return Err(no("bad_field", "Folder isn't a valid folder path.", "Give a path such as Clients/Active, or leave it empty for the whole drive."));
    }
    if folder.is_empty() && connector == "files" {
        return Err(no("missing_field", "Fill in Folder.", "Give the folder the workbooks are in, such as Lists/Prices."));
    }
    if !folder.is_empty() {
        dsn.push_str(&format!("&folder={}", encoded(folder)));
    }
    Ok(dsn)
}

/// One of a login's settings, after its `?`, as it's written there.
fn setting<'a>(login: &'a str, name: &str) -> Option<&'a str> {
    login.split_once('?')?.1.split('&').find_map(|pair| pair.split_once('=').filter(|(key, _)| *key == name).map(|(_, value)| value))
}

/// The host and port a login composed here goes to, for an address-shaped one: a database's, a store's, a service's, a
/// mail server's or an SFTP server's. None for a folder.
pub fn host_of(login: &str) -> Option<(String, u16)> {
    let (scheme, rest) = login.split_once("://")?;
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let authority = authority.rsplit_once('@').map(|(_, a)| a).unwrap_or(authority);
    let default = match scheme {
        "https" => 443,
        "http" => 80,
        "sftp" => 22,
        "postgresql" | "postgres" => 5432,
        "mysql" => 3306,
        "mssql" => 1433,
        "jmaps" => 443,
        "jmap" => 80,
        "smtp" => match setting(login, "security") {
            Some("tls") => 465,
            Some("none") => 25,
            _ => 587,
        },
        _ => return None,
    };
    let address = sepia_gateway::hosts::parse(&format!("https://{authority}"))?;
    Some((address.host.trim_start_matches('[').trim_end_matches(']').to_string(), address.port.unwrap_or(default)))
}

/// The mail servers a mailbox's login goes to: the one it sends through, or speaks JMAP to, and the one it's read from
/// over IMAP, if it is.
fn mail_hosts(login: &str) -> Vec<(String, u16)> {
    let Some((host, port)) = host_of(login) else { return Vec::new() };
    let imap = login.starts_with("smtp://").then(|| setting(login, "imap")?.parse().ok()).flatten();
    let read_at = imap.map(|port| (setting(login, "imap_host").unwrap_or(&host).to_string(), port));
    std::iter::once((host, port)).chain(read_at).collect()
}

/// The ports mail is read on over IMAP.
const IMAP_PORTS: [u16; 2] = [993, 143];

/// Why a mailbox's password can't go to one mail server, in production or not as `production` says: it's on a private
/// network and isn't the host and port pinned for this source. A host pinned at the port it's sent to is read over IMAP
/// too, since that's the same server and a source has one pin.
pub fn mail_server_refused_in(client: &mut postgres::Client, source: &str, host: &str, port: u16, production: bool) -> Option<Value> {
    // A mail server on this machine has a rule of its own, where its address is read.
    if sepia_gateway::hosts::is_local(host) {
        return None;
    }
    let why = crate::peers::refused_in(client, source, host, port, production)?;
    let sent_to = crate::peers::pinned(client, source).filter(|_| IMAP_PORTS.contains(&port));
    if sent_to.is_some_and(|pin| crate::peers::refused_in(client, source, host, pin.port, production).is_none()) {
        return None;
    }
    Some(no(
        "private_not_pinned",
        format!("The mailbox can't be used: {why}."),
        format!("Pin the server for {source} with POST /api/manager/sources/peer, at the port mail is sent to. It's then read on 993 or 143 too, under the same name. Or give a mail server on the internet."),
    ))
}

/// Refuses a mail server a mailbox's password mustn't go to, before anything is sent there.
pub(crate) fn mail_server_refused(engine: &mut Engine<'_>, source: &str, host: &str, port: u16) -> Result<(), Value> {
    mail_server_refused_in(&mut engine.client, source, host, port, sepia_gateway::hosts::in_production()).map_or(Ok(()), Err)
}

/// Why a mailbox's login can't be used: one of its servers may not be reached.
pub fn mail_refused_in(client: &mut postgres::Client, source: &str, login: &str, production: bool) -> Option<Value> {
    mail_hosts(login).iter().find_map(|(host, port)| mail_server_refused_in(client, source, host, *port, production))
}

fn mail_refused(engine: &mut Engine<'_>, source: &str, login: &str) -> Result<(), Value> {
    mail_refused_in(&mut engine.client, source, login, sepia_gateway::hosts::in_production()).map_or(Ok(()), Err)
}

/// Seals a login for a source and keeps it, replacing any it had.
fn keep(engine: &mut Engine<'_>, actor: &Actor, name: &str, connector: &str, how: &str, login: &str) -> Result<(), Value> {
    let key = Key::from_env().map_err(|why| no("no_secrets_key", why.message(), sealed::HOW_TO_SET))?;
    let sealed = key.seal(&sealed::source_login(name, connector), login).map_err(|why| no("not_sealed", why, "Try again."))?;
    engine
        .client
        .execute(
            "INSERT INTO sepia.source_logins (source, connector, how, key_id, nonce, sealed, given_by) VALUES ($1, $2, $3, $4, $5, $6, $7)
             ON CONFLICT (source) DO UPDATE SET connector = EXCLUDED.connector, how = EXCLUDED.how, key_id = EXCLUDED.key_id, nonce = EXCLUDED.nonce,
               sealed = EXCLUDED.sealed, given_by = EXCLUDED.given_by, given_at = now()",
            &[&name, &connector, &how, &sealed.key_id, &sealed.nonce, &sealed.sealed, &actor.id],
        )
        .map(|_| ())
        .map_err(|_| no("not_kept", "The login couldn't be kept, so nothing changed.", "Try again in a minute."))
}

/// Seals a login for a system that isn't read as a source, such as the mailbox Settings' Email sends from. A mailbox
/// somebody typed is checked against the source's pin. The mail server Sepia runs is pinned as it's turned on.
pub fn seal_login(engine: &mut Engine<'_>, actor: &Actor, name: &str, connector: &str, how: &str, login: &str) -> Result<(), Value> {
    if connector == "mail" && how == "typed" {
        mail_refused(engine, name, login)?;
    }
    keep(engine, actor, name, connector, how, login)
}

/// Seals the firm's mailbox's login, and keeps what was found of it, so its sheet shows it: the server, and the address.
/// Never the login.
pub(crate) fn keep_mailbox(engine: &mut Engine<'_>, actor: &Actor, name: &str, how: &str, found: &Value, login: &str) -> Result<(), Value> {
    mail_refused(engine, name, login)?;
    keep(engine, actor, name, "mail", how, login)?;
    let shown = json!({ "system": name, "line": found["line"], "address": found["address"], "kind": found["kind"] });
    engine.client.execute("INSERT INTO sepia.settings (key, value) VALUES ('mailbox', $1) ON CONFLICT (key) DO UPDATE SET value = EXCLUDED.value", &[&shown]).ok();
    Ok(())
}

/// Refuses a login given here when the variable is set, because the variable wins.
pub(crate) fn variable_wins(name: &str) -> Option<Value> {
    crate::sources::login_set(name).then(|| {
        let env = crate::sources::dsn_env(name);
        no("variable_set", format!("{env} is set where Sepia runs, and it wins over a login given here."), format!("Check {name} with it, or remove {env} where Sepia runs to give its login here."))
    })
}

/// `POST /api/manager/sources/login`: a login typed in the sheet for a source. It's checked with the worker first, as
/// the connector would read it, and sealed and kept only if the source answers.
pub fn give(engine: &mut Engine<'_>, actor: &Actor, worker: &Worker, body: &Value) -> Value {
    if let Err(no) = manager::sourcing(engine, actor, "source.login", &on_record(body)) {
        return no;
    }
    // Mailboxes are connected in Build's Sources under connector "mail" (even before Email is installed).
    if body["connector"].as_str().map(str::trim) == Some("mail") {
        let name = body["name"].as_str().unwrap_or("mailbox").trim();
        if !crate::sources::is_a_plain_name(name) {
            return no("bad_source", "A source's name is lowercase letters, digits and underscores, starting with a letter.", "Choose a name such as mailbox.");
        }
        if let Some(no) = variable_wins(name) {
            return no;
        }
        if let Err(why) = Key::from_env() {
            return no("no_secrets_key", why.message(), format!("{} Or set {} to its login.", sealed::HOW_TO_SET, crate::sources::dsn_env(name)));
        }
        let preset = body["preset"].as_str().map(str::trim).filter(|s| !s.is_empty());
        let (found, login) = match crate::setups::check_mailbox_fields(engine, name, preset, &body["login"]) {
            Ok(res) => res,
            Err(no) => return no,
        };
        let how = preset.unwrap_or("typed");
        if let Err(no) = keep_mailbox(engine, actor, name, how, &found, &login) {
            return no;
        }
        return json!({ "ok": true, "sealed": true, "source": name, "connector": "mail", "line": found["line"], "address": found["address"] });
    }
    // An outside service an action calls isn't read, so it's checked here, by its address, and nothing is sent to it.
    if body["connector"].as_str().map(str::trim) == Some("webhook") {
        let name = body["name"].as_str().unwrap_or_default().trim();
        if !crate::sources::is_a_plain_name(name) {
            return no("bad_source", "A system's name is lowercase letters, digits and underscores, starting with a letter.", "Choose a name such as delivery.");
        }
        if let Some(no) = variable_wins(name) {
            return no;
        }
        if let Err(why) = Key::from_env() {
            return no("no_secrets_key", why.message(), format!("{} Or set {} to its login.", sealed::HOW_TO_SET, crate::sources::dsn_env(name)));
        }
        let login = match compose("webhook", None, &body["login"]) {
            Ok(login) => login,
            Err(no) => return no,
        };
        if let Err(no) = keep(engine, actor, name, "webhook", "typed", &login) {
            return no;
        }
        return json!({ "ok": true, "sealed": true, "source": name, "connector": "webhook", "read_only": false, "names": [] });
    }
    // A backup destination is checked by Backups' own steps, reach, sign in, write, read and delete, and is used
    // from the next backup once it's sealed. Its host is checked against the source's pin first, in production.
    if body["connector"].as_str().map(str::trim) == Some("restic") {
        let name = body["name"].as_str().unwrap_or_default().trim();
        if !crate::sources::is_a_plain_name(name) {
            return no("bad_source", "A destination's name is lowercase letters, digits and underscores, starting with a letter.", "Choose a name such as backup_nas.");
        }
        if let Some(no) = variable_wins(name) {
            return no;
        }
        if let Err(why) = Key::from_env() {
            return no("no_secrets_key", why.message(), sealed::HOW_TO_SET);
        }
        let kind = body["preset"].as_str().unwrap_or("s3");
        return crate::ops_hooks::seal_backup_destination(engine, actor, name, kind, body["label"].as_str().unwrap_or_default(), &body["login"], true);
    }
    let lowest = engine.compiled.ontology.levels.first().cloned().unwrap_or_else(|| "public".to_string());
    let source = match crate::sources::given(body, &lowest) {
        Ok(source) => source,
        Err(no) => return no,
    };
    if let Some(no) = variable_wins(&source.name) {
        return no;
    }
    if let Err(why) = Key::from_env() {
        return no("no_secrets_key", why.message(), format!("{} Or set {} to its login.", sealed::HOW_TO_SET, crate::sources::dsn_env(&source.name)));
    }
    let login = match compose(&source.connector, source.preset.as_deref(), &body["login"]) {
        Ok(login) => login,
        Err(no) => return no,
    };
    // In production, a private host only once it's pinned for this source, said before anything is sent or kept.
    if let Some((host, port)) = host_of(&login)
        && !sepia_gateway::hosts::is_local(&host)
        && let Some(why) = crate::peers::refused(&mut engine.client, &source.name, &host, port)
    {
        return no(
            "private_not_pinned",
            format!("The login can't be used: {why}."),
            format!("Pin the host and port for {} with POST /api/manager/sources/peer, or give an address on the internet.", source.name),
        );
    }
    let mut outcome = manager::check_given(engine, actor, worker, &source, Some(&login));
    if outcome["ok"] == true {
        // A ready kind of system is kept as how it was given, so Connect shows which tile it came from.
        let how = source.preset.as_deref().unwrap_or("typed");
        if let Err(no) = keep(engine, actor, &source.name, &source.connector, how, &login) {
            return no;
        }
        outcome["sealed"] = json!(true);
    }
    outcome
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_typed_login_is_written_as_its_connector_reads_it_and_a_refusal_never_quotes_it() {
        let pg = compose("postgres", None, &json!({ "host": "db.example.com:5432", "database": "erp", "user": "rosa", "password": "p@ss/w:rd" })).unwrap();
        assert_eq!(pg, "postgresql://rosa:p%40ss%2Fw%3Ard@db.example.com:5432/erp?sslmode=require");
        // On this machine it needs no TLS, and a cloud's metadata service is never a database.
        assert_eq!(compose("postgres", None, &json!({ "host": "localhost:5433", "database": "erp", "user": "rosa", "password": "x" })).unwrap(), "postgresql://rosa:x@localhost:5433/erp");
        assert_eq!(compose("postgres", None, &json!({ "host": "169.254.169.254", "database": "erp", "user": "rosa", "password": "x" })).unwrap_err()["error"], "not_a_database");
        assert_eq!(compose("stripe", None, &json!({ "key": "rk_test_abc123" })).unwrap(), "rk_test_abc123");
        let sf = compose("salesforce", None, &json!({ "address": "acme.my.salesforce.com", "token": "00D!x" })).unwrap();
        assert_eq!(sf, "https://acme.my.salesforce.com?access_token=00D%21x");
        let rest = compose("rest", None, &json!({ "address": "https://api.example.com/v1", "key": "k&y" })).unwrap();
        assert_eq!(rest, "https://api.example.com?key=k%26y");
        let lake = compose("lake", None, &json!({ "address": "s3.eu-central-1.amazonaws.com", "bucket": "acme-share", "prefix": "/clients/a b/", "key": "AK", "secret": "s/e+c", "region": "" })).unwrap();
        assert_eq!(lake, "https://s3.eu-central-1.amazonaws.com/acme-share/clients/a%20b?key=AK&secret=s%2Fe%2Bc");
        let webdav = compose("lake", Some("webdav"), &json!({ "address": "cloud.example.com/remote.php/dav/files/alice", "user": "alice", "password": "p@ss/w:rd" })).unwrap();
        assert_eq!(webdav, "https://cloud.example.com/remote.php/dav/files/alice?backend=webdav&user=alice&password=p%40ss%2Fw%3Ard");
        let gdrive = compose("lake", Some("google_drive"), &json!({ "token": "ya29.abc", "folder": "1FolderId" })).unwrap();
        assert_eq!(gdrive, "https://www.googleapis.com/drive/v3?backend=google_drive&access_token=ya29.abc&folder=1FolderId");
        let onedrive = compose("lake", Some("onedrive"), &json!({ "token": "eyJ.abc", "folder": "Clients/Acme" })).unwrap();
        let key = format!("SHA256:{}", "Ab+/".repeat(10) + "xyz");
        let sftp = compose("lake", Some("sftp"), &json!({ "host": "100.64.0.7:2222", "prefix": "/share/a b/", "user": "rosa", "password": "p@ss/w:rd", "host_key": key })).unwrap();
        assert_eq!(sftp, format!("sftp://100.64.0.7:2222/share/a%20b?user=rosa&password=p%40ss%2Fw%3Ard&host_key={}", encoded(&key)));
        assert_eq!(host_of(&sftp), Some(("100.64.0.7".to_string(), 2222)));
        assert_eq!(host_of("postgresql://rosa:x@db.internal/erp?sslmode=require"), Some(("db.internal".to_string(), 5432)));
        assert_eq!(host_of("https://dav.example.com/remote.php?backend=webdav"), Some(("dav.example.com".to_string(), 443)));
        assert_eq!(host_of("/srv/files"), None);
        // A mail server's port, when the login leaves it out, is the one its connector uses.
        for (login, port) in [
            ("smtp://rosa:p%40ss@mail.internal:2525?security=starttls&from=a%40b.example", 2525),
            ("smtp://rosa:x@mail.internal?from=a%40b.example&imap_security=tls", 587),
            ("smtp://rosa:x@mail.internal?security=tls&from=a%40b.example", 465),
            ("smtp://mail.internal?security=none&from=a%40b.example", 25),
            ("jmaps://rosa:x@mail.internal?from=a%40b.example", 443),
            ("jmap://sepia-master:x@mail.internal:8080?master=1", 8080),
        ] {
            assert_eq!(host_of(login), Some(("mail.internal".to_string(), port)), "{login}");
        }
        let read = "smtp://rosa:x@10.0.0.5:587?security=starttls&from=a%40b.example&imap=993&imap_host=10.0.0.6&imap_security=tls";
        assert_eq!(mail_hosts(read), [("10.0.0.5".to_string(), 587), ("10.0.0.6".to_string(), 993)]);
        assert_eq!(mail_hosts("jmaps://rosa:x@10.0.0.5?from=a%40b.example&imap=993"), [("10.0.0.5".to_string(), 443)]);
        for wrong in [
            json!({ "host": "169.254.169.254", "user": "rosa", "password": "hunter2", "host_key": key }),
            json!({ "host": "nas", "user": "rosa", "password": "hunter2", "host_key": "MD5:aa" }),
            json!({ "host": "nas", "user": "rosa", "password": "hunter2", "host_key": key, "prefix": "../etc" }),
            json!({ "host": "nas/x", "user": "rosa", "password": "hunter2", "host_key": key }),
        ] {
            let refused = compose("lake", Some("sftp"), &wrong).unwrap_err();
            assert!(!refused.to_string().contains("hunter2"), "{refused}");
        }
        assert_eq!(onedrive, "https://graph.microsoft.com/v1.0?backend=onedrive&access_token=eyJ.abc&folder=Clients%2FAcme");
        // Sheets in a drive are read from the same place with the same login, and only from a folder that's named.
        assert_eq!(compose("files", Some("onedrive"), &json!({ "token": "eyJ.abc", "folder": "Clients/Acme" })).unwrap(), onedrive);
        assert_eq!(compose("files", Some("google_drive"), &json!({ "token": "ya29.abc", "folder": "1FolderId" })).unwrap(), gdrive);
        for preset in ["onedrive", "google_drive"] {
            assert_eq!(compose("files", Some(preset), &json!({ "token": "hunter2", "folder": " " })).unwrap_err()["error"], "missing_field");
        }
        let hubspot = compose("hubspot", None, &json!({ "token": "pat-na1-abc_1" })).unwrap();
        assert_eq!(hubspot, "https://api.hubapi.com?token=pat-na1-abc_1");
        assert_eq!(compose("hubspot", None, &json!({ "address": "api.hubapi.com", "token": "pat" })).unwrap(), "https://api.hubapi.com?token=pat");
        for (address, secret, login) in [
            ("kessler.myshopify.com", "shpss_1", "client_id=c1&client_secret=shpss_1"),
            ("https://admin.shopify.com/store/kessler/products?x=1", "shpat_1", "token=shpat_1"),
        ] {
            assert_eq!(compose("shopify", None, &json!({ "address": address, "client": "c1", "secret": secret })).unwrap(), format!("https://kessler.myshopify.com?{login}"));
        }
        let jira = compose("jira", None, &json!({ "address": "https://kessler.atlassian.net/jira/projects", "user": "rosa@kessler.example", "token": "ATATT3x=AB" })).unwrap();
        assert_eq!(jira, "https://kessler.atlassian.net?user=rosa%40kessler.example&token=ATATT3x%3DAB");
        for account in ["KESSLER-BAU_1", "https://app.snowflake.com/kessler/bau_1/#/homepage", "https://kessler-bau-1.snowflakecomputing.com"] {
            let snowflake = compose("snowflake", None, &json!({ "account": account, "database": "SHOP", "warehouse": "my wh", "role": "", "token": "eyJ.abc" })).unwrap();
            assert_eq!(snowflake, "https://kessler-bau-1.snowflakecomputing.com/SHOP?warehouse=my%20wh&token=eyJ.abc");
        }
        let mysql = compose("mysql", None, &json!({ "host": "DB.example.com", "database": "shop", "user": "rosa", "password": "p@ss/w:rd" })).unwrap();
        assert_eq!(mysql, "mysql://rosa:p%40ss%2Fw%3Ard@db.example.com/shop");
        let mssql = compose("mssql", None, &json!({ "host": "10.0.0.4:14330", "database": "erp", "user": "rosa", "password": "x;}" })).unwrap();
        assert_eq!(mssql, "mssql://rosa:x%3B%7D@10.0.0.4:14330/erp");

        let refused = [
            compose("stripe", None, &json!({ "key": "sk_live_hunter2" })),
            compose("salesforce", None, &json!({ "address": "https://evil.example/salesforce.com", "token": "hunter2" })),
            compose("salesforce", None, &json!({ "address": "https://salesforce.com.evil.example", "token": "hunter2" })),
            compose("rest", None, &json!({ "address": "http://api.example.com", "key": "hunter2" })),
            compose("rest", None, &json!({ "address": "https://rosa:hunter2@api.example.com", "key": "x" })),
            compose("postgres", None, &json!({ "host": "db/hunter2", "database": "erp", "user": "rosa", "password": "x" })),
            compose("postgres", None, &json!({ "host": "db", "database": "erp", "user": "rosa" })),
            compose("mail", None, &json!({ "key": "hunter2" })),
            compose("lake", None, &json!({ "address": "http://lake.example.com", "bucket": "share", "key": "x", "secret": "hunter2" })),
            compose("lake", None, &json!({ "address": "https://lake.example.com", "bucket": "../hunter2", "key": "x", "secret": "y" })),
            compose("lake", None, &json!({ "address": "https://lake.example.com", "bucket": "share", "prefix": "a/../hunter2", "key": "x", "secret": "y" })),
            compose("lake", None, &json!({ "address": "https://lake.example.com", "bucket": "share", "key": "hunter2" })),
            compose("lake", Some("webdav"), &json!({ "address": "http://dav.example.com", "user": "rosa", "password": "hunter2" })),
            compose("lake", Some("webdav"), &json!({ "address": "https://dav.example.com/../secret", "user": "rosa", "password": "hunter2" })),
            compose("lake", Some("google_drive"), &json!({ "address": "https://evil.example/drive/v3", "token": "hunter2" })),
            compose("lake", Some("onedrive"), &json!({ "address": "https://evil.example/v1.0", "token": "hunter2" })),
            compose("lake", Some("onedrive"), &json!({ "token": "hunter2", "folder": "../x" })),
            compose("files", Some("onedrive"), &json!({ "address": "https://evil.example/v1.0", "token": "hunter2", "folder": "x" })),
            compose("files", Some("google_drive"), &json!({ "address": "https://evil.example/drive/v3", "token": "hunter2", "folder": "x" })),
            compose("hubspot", None, &json!({ "address": "https://evil.example", "token": "hunter2" })),
            compose("hubspot", None, &json!({ "address": "https://app.hubapi.com", "token": "hunter2" })),
            compose("hubspot", None, &json!({ "address": "https://api.hubapi.com.evil.example", "token": "hunter2" })),
            compose("hubspot", None, &json!({ "address": "https://169.254.169.254", "token": "hunter2" })),
            compose("hubspot", None, &json!({ "token": "hunter2\r\nX-Evil: 1" })),
            compose("shopify", None, &json!({ "address": "https://kessler.myshopify.com.evil.example", "client": "c1", "secret": "hunter2" })),
            compose("shopify", None, &json!({ "address": "https://admin.shopify.com/store/kessler", "client": "c1", "secret": "hunter2\r\nX-Evil: 1" })),
            compose("shopify", None, &json!({ "address": "kessler.myshopify.com", "secret": "hunter2" })),
            compose("jira", None, &json!({ "address": "https://evil.example/kessler.atlassian.net", "user": "rosa", "token": "hunter2" })),
            compose("jira", None, &json!({ "address": "https://kessler.atlassian.net:8443", "user": "rosa", "token": "hunter2" })),
            compose("snowflake", None, &json!({ "account": "evil.example/x.snowflakecomputing.com", "database": "D", "warehouse": "W", "token": "hunter2" })),
            compose("snowflake", None, &json!({ "account": "kessler", "database": "D", "warehouse": "W", "token": "hunter2 x" })),
            compose("mysql", None, &json!({ "host": "169.254.169.254", "database": "shop", "user": "rosa", "password": "hunter2" })),
            compose("mysql", None, &json!({ "host": "metadata.google.internal", "database": "shop", "user": "rosa", "password": "hunter2" })),
            compose("mssql", None, &json!({ "host": "[fe80::1]", "database": "erp", "user": "rosa", "password": "hunter2" })),
            compose("mssql", None, &json!({ "host": "0.0.0.0:1433", "database": "erp", "user": "rosa", "password": "hunter2" })),
            compose("mssql", None, &json!({ "host": "db/hunter2", "database": "erp", "user": "rosa", "password": "x" })),
            compose("mssql", None, &json!({ "host": "db:hunter2", "database": "erp", "user": "rosa", "password": "x" })),
        ];
        for r in refused {
            let said = r.unwrap_err().to_string();
            assert!(!said.contains("hunter2") && !said.contains("rosa"), "{said}");
        }
    }

    #[test]
    fn only_the_source_and_connector_go_on_the_record() {
        let recorded = on_record(&json!({ "name": "erp", "connector": "postgres", "login": { "host": "db.internal", "password": "hunter2" } }));
        let text = recorded.to_string();
        assert!(text.contains("erp") && !text.contains("hunter2") && !text.contains("db.internal"), "{text}");
    }
}
