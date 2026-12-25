//! Logins given in Build's Connect: typed in the sheet, or signed in with the system, and kept only
//! sealed (`sepia_gateway::sealed`) in `sepia.source_logins`, under the key in `SEPIA_SECRETS_KEY`.
//!
//! A login is write-only. Nothing here returns it, and the engine never opens one: the worker does, when it starts a
//! connector, and hands it over as it hands over `SEPIA_SOURCE_<SOURCE>_DSN`, which wins whenever it's set. What goes on
//! the record of each step is the source's name and connector, never a field of its login, and what comes back says
//! what went wrong in Sepia's own words. A typed login is checked before it's kept, so a wrong one isn't sealed.
//!
//! Giving, checking or replacing a login is for whoever may add a source: they may manage and have Build.
//!
//! Signing in with the system is Salesforce's OAuth web-server flow, with PKCE, when its connected app is set where
//! Sepia runs (`SEPIA_KEY_SALESFORCE_CLIENT_ID` and `SEPIA_KEY_SALESFORCE_CLIENT_SECRET`). The code and the token only
//! go to Salesforce's own hosts. Without the app, the sheet takes a pasted token instead.

use crate::manager::{self, Worker};
use crate::{Actor, Engine};
use sepia_gateway::sealed::{self, Key};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The variables that hold Salesforce's connected app, for signing in with Salesforce.
pub const SALESFORCE_CLIENT_ID: &str = "SEPIA_KEY_SALESFORCE_CLIENT_ID";
pub const SALESFORCE_CLIENT_SECRET: &str = "SEPIA_KEY_SALESFORCE_CLIENT_SECRET";
/// Where Salesforce signs people in, if not `https://login.salesforce.com`: a sandbox's `https://test.salesforce.com`,
/// or a My Domain.
pub const SALESFORCE_LOGIN: &str = "SEPIA_SALESFORCE_LOGIN_URL";
/// The folder a files source chosen in the browser has to be inside. Without it, a folder only comes from the variable.
pub const FILES_ROOT: &str = "SEPIA_FILES_ROOT";

/// How long a sign-in with a system can take, from start to finish.
const MINUTES_TO_FINISH: i32 = 10;

/// The most characters a typed field may hold.
const LONGEST_FIELD: usize = 2000;

fn no(code: &str, message: impl Into<String>, fix: impl Into<String>) -> Value {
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

/// What Connect can offer here: sealing logins, signing in with Salesforce, choosing a folder.
pub fn offered() -> Value {
    json!({ "sealing": Key::is_set(), "salesforce": salesforce_app().is_some(), "files": files_root().is_some() })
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
fn encoded(text: &str) -> String {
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
fn address(text: &str, label: &str, hosts: Option<&[&str]>) -> Result<String, Value> {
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

/// Salesforce's own hosts, which a Salesforce login and code may go to.
const SALESFORCE_HOSTS: [&str; 1] = [".salesforce.com"];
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
            let base = address(field(login, "address", "Address")?, "Address", Some(&SALESFORCE_HOSTS))?;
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
        // Google Drive, host-pinned to googleapis.com (or local fake when allowed). Its sheets are read as tables only
        // from a folder somebody named.
        ("lake" | "files", Some("google_drive")) => {
            let given_addr = login["address"].as_str().map(str::trim).filter(|s| !s.is_empty());
            let base = match given_addr {
                Some(raw) => address_with_path(raw, "Address", Some(&GOOGLE_API_HOSTS))?,
                None => "https://www.googleapis.com/drive/v3".to_string(),
            };
            let token = field(login, "token", "Access token")?;
            if token.chars().any(|c| c.is_whitespace() || c.is_control()) {
                return Err(no("bad_field", "Access token holds characters a token can't.", "Paste the token whole, with no spaces."));
            }
            let mut dsn = format!("{base}?backend=google_drive&access_token={}", encoded(token));
            let folder = login["folder"].as_str().map(str::trim).unwrap_or("");
            if folder.is_empty() && connector == "files" {
                return Err(no("missing_field", "Fill in Folder ID.", "Give the ID of the folder the sheets are in: the last part of its address in Google Drive."));
            }
            if !folder.is_empty() {
                if folder.chars().any(|c| c.is_whitespace() || c.is_control() || c == '/' || c == '\\') {
                    return Err(no("bad_field", "Folder ID holds characters an ID can't.", "Give a Google Drive folder ID, or leave it empty for all files."));
                }
                dsn.push_str(&format!("&folder={}", encoded(folder)));
            }
            Ok(dsn)
        }
        // OneDrive / SharePoint via Microsoft Graph, host-pinned to microsoft.com (or local fake when allowed).
        ("lake" | "files", Some("onedrive")) => {
            let given_addr = login["address"].as_str().map(str::trim).filter(|s| !s.is_empty());
            let base = match given_addr {
                Some(raw) => address_with_path(raw, "Address", Some(&MS_GRAPH_HOSTS))?,
                None => "https://graph.microsoft.com/v1.0".to_string(),
            };
            let token = field(login, "token", "Access token")?;
            if token.chars().any(|c| c.is_whitespace() || c.is_control()) {
                return Err(no("bad_field", "Access token holds characters a token can't.", "Paste the token whole, with no spaces."));
            }
            let mut dsn = format!("{base}?backend=onedrive&access_token={}", encoded(token));
            if let Some(drive_id) = login["drive_id"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
                if drive_id.chars().any(|c| c.is_whitespace() || c.is_control() || c == '/') {
                    return Err(no("bad_field", "Drive ID holds characters an ID can't.", "Give a SharePoint/OneDrive drive ID, or leave it empty for your drive."));
                }
                dsn.push_str(&format!("&drive_id={}", encoded(drive_id)));
            }
            let folder = login["folder"].as_str().map(|p| p.trim().trim_matches('/')).unwrap_or("");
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

/// The host and port a login composed here goes to, for an address-shaped one: a database's, a store's, a service's or
/// an SFTP server's. None for a folder.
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
        _ => return None,
    };
    let address = sepia_gateway::hosts::parse(&format!("https://{authority}"))?;
    Some((address.host.trim_start_matches('[').trim_end_matches(']').to_string(), address.port.unwrap_or(default)))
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

/// Seals a login for a system that isn't read as a source, such as the mailbox Settings' Email sends from.
pub(crate) fn seal_login(engine: &mut Engine<'_>, actor: &Actor, name: &str, connector: &str, how: &str, login: &str) -> Result<(), Value> {
    keep(engine, actor, name, connector, how, login)
}

/// Refuses a login given here when the variable is set, because the variable wins.
fn variable_wins(name: &str) -> Option<Value> {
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
        let (found, login) = match crate::setups::check_mailbox_fields(preset, &body["login"]) {
            Ok(res) => res,
            Err(no) => return no,
        };
        let how = preset.unwrap_or("typed");
        if let Err(no) = keep(engine, actor, name, "mail", how, &login) {
            return no;
        }
        let shown = json!({ "system": name, "line": found["line"], "address": found["address"], "kind": found["kind"] });
        engine.client.execute("INSERT INTO sepia.settings (key, value) VALUES ('mailbox', $1) ON CONFLICT (key) DO UPDATE SET value = EXCLUDED.value", &[&shown]).ok();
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
    if body["connector"].as_str().map(str::trim) == Some(crate::backups::CONNECTOR) {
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
        return crate::backups::seal_destination(engine, actor, name, kind, body["label"].as_str().unwrap_or_default(), &body["login"], true);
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

/// Salesforce's connected app, if it's set where Sepia runs: its client id and secret, and where it signs people in.
struct SalesforceApp {
    client_id: String,
    client_secret: String,
    login: String,
}

fn salesforce_app() -> Option<SalesforceApp> {
    let client_id = sepia_gateway::keys::value(SALESFORCE_CLIENT_ID)?;
    let client_secret = sepia_gateway::keys::value(SALESFORCE_CLIENT_SECRET)?;
    let login = std::env::var(SALESFORCE_LOGIN).ok().map(|l| l.trim().trim_end_matches('/').to_string()).filter(|l| !l.is_empty()).unwrap_or_else(|| "https://login.salesforce.com".to_string());
    // The code and the app's secret only go to Salesforce's own hosts.
    let login = address(&login, SALESFORCE_LOGIN, Some(&SALESFORCE_HOSTS)).ok()?;
    Some(SalesforceApp { client_id, client_secret, login })
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(20))).http_status_as_error(false).max_redirects(0).build().into()
}

/// A word Salesforce said, such as `invalid_grant`, kept only if it's a plain code.
fn plain_code(said: &str) -> String {
    let code: String = said.chars().take(60).filter(|c| c.is_ascii_alphanumeric() || *c == '_').collect();
    if code.is_empty() { "no reason".to_string() } else { code }
}

/// `POST /api/manager/sources/salesforce`: starts signing in with Salesforce for a source. Gives the address to send
/// the browser to. `origin` is Sepia's own address as the browser has it, which Salesforce sends the browser back to.
pub fn salesforce_start(engine: &mut Engine<'_>, actor: &Actor, body: &Value) -> Value {
    let asked = json!({ "name": body["name"], "connector": "salesforce" });
    if let Err(no) = manager::sourcing(engine, actor, "source.sign_in", &asked) {
        return no;
    }
    let lowest = engine.compiled.ontology.levels.first().cloned().unwrap_or_else(|| "public".to_string());
    let source = match crate::sources::given(&asked, &lowest) {
        Ok(source) => source,
        Err(no) => return no,
    };
    if let Some(no) = variable_wins(&source.name) {
        return no;
    }
    if let Err(why) = Key::from_env() {
        return no("no_secrets_key", why.message(), sealed::HOW_TO_SET);
    }
    let Some(app) = salesforce_app() else {
        return no("no_sign_in", "Signing in with Salesforce isn't set up here.", format!("Set {SALESFORCE_CLIENT_ID} and {SALESFORCE_CLIENT_SECRET} where Sepia runs to its connected app, or paste a token."));
    };
    let origin = body["origin"].as_str().unwrap_or_default().trim_end_matches('/');
    let plain_origin = sepia_gateway::hosts::parse(origin).is_some_and(|a| a.https || sepia_gateway::hosts::is_local(&a.host)) && !origin.contains(['?', '#', '@']) && origin.matches('/').count() == 2;
    if !plain_origin {
        return no("bad_origin", "Sepia's address isn't one Salesforce can send you back to.", "Open Sepia over https, or on this machine, and start again.");
    }
    let redirect = format!("{origin}/api/manager/sources/salesforce/callback");
    let (state, verifier) = match (crate::oidc::random(24), crate::oidc::random(48)) {
        (Ok(state), Ok(verifier)) => (state, verifier),
        _ => return no("failed", "A sign-in couldn't be started.", "Try again."),
    };
    let challenge = crate::oidc::base64url(&Sha256::digest(verifier.as_bytes()));
    let kept = engine
        .client
        .batch_execute(&format!("DELETE FROM sepia.source_sign_ins WHERE started_at < now() - interval '{MINUTES_TO_FINISH} minutes'"))
        .and_then(|_| {
            engine.client.execute(
                "INSERT INTO sepia.source_sign_ins (state, source, connector, verifier, redirect, started_by) VALUES ($1, $2, 'salesforce', $3, $4, $5)",
                &[&state, &source.name, &verifier, &redirect, &actor.id],
            )
        });
    if kept.is_err() {
        return no("failed", "A sign-in couldn't be started.", "Try again in a minute.");
    }
    let location = format!(
        "{}/services/oauth2/authorize?response_type=code&client_id={}&redirect_uri={}&scope={}&state={state}&code_challenge={challenge}&code_challenge_method=S256",
        app.login,
        encoded(&app.client_id),
        encoded(&redirect),
        encoded("api refresh_token"),
    );
    json!({ "location": location, "source": source.name })
}

/// `GET /api/manager/sources/salesforce/callback`: finishes signing in with Salesforce, in the browser of whoever
/// started it. Seals what Salesforce gave and gives the source's name, or says what went wrong in Sepia's words.
pub fn salesforce_finish(engine: &mut Engine<'_>, actor: &Actor, query: &str) -> Result<String, String> {
    let params: Vec<(String, String)> = query.split('&').filter_map(|p| p.split_once('=')).map(|(k, v)| (crate::oidc::decoded(k), crate::oidc::decoded(v))).collect();
    let param = |k: &str| params.iter().find(|(name, _)| name == k).map(|(_, v)| v.clone());
    let refused = |engine: &mut Engine<'_>, source: &Value, why: String| {
        engine.log_helper(actor, "manager.source.signed_in", &json!({ "name": source, "connector": "salesforce" }), "refused");
        why
    };
    let Some(state) = param("state") else { return Err(refused(engine, &Value::Null, "Salesforce gave no state. Start again.".to_string())) };
    // Each sign-in is finished once, soon after it started, and only by whoever started it.
    let pending = engine.client.query_opt(
        &format!("DELETE FROM sepia.source_sign_ins WHERE state = $1 AND started_at > now() - interval '{MINUTES_TO_FINISH} minutes' RETURNING source, verifier, redirect, started_by"),
        &[&state],
    );
    let Ok(Some(pending)) = pending else { return Err(refused(engine, &Value::Null, "This sign-in ran out, or was already used. Start again.".to_string())) };
    let (name, verifier, redirect, started_by): (String, String, String, String) = (pending.get(0), pending.get(1), pending.get(2), pending.get(3));
    let named = json!(name);
    if started_by != actor.id {
        return Err(refused(engine, &named, "This sign-in was started by someone else. Start again.".to_string()));
    }
    if let Some(error) = param("error") {
        return Err(refused(engine, &named, format!("Salesforce said no: {}.", plain_code(&error))));
    }
    let Some(code) = param("code") else { return Err(refused(engine, &named, "Salesforce gave no code. Start again.".to_string())) };
    if let Err(no) = manager::sourcing(engine, actor, "source.signed_in", &json!({ "name": name, "connector": "salesforce" })) {
        return Err(no["message"].as_str().unwrap_or("This isn't yours to connect.").to_string());
    }
    if let Some(no) = variable_wins(&name) {
        return Err(no["message"].as_str().unwrap_or_default().to_string());
    }
    let app = salesforce_app().ok_or("Signing in with Salesforce isn't set up here any more.")?;
    let form = [
        ("grant_type", "authorization_code".to_string()),
        ("code", code),
        ("client_id", app.client_id.clone()),
        ("client_secret", app.client_secret.clone()),
        ("redirect_uri", redirect),
        ("code_verifier", verifier),
    ];
    let body: String = form.iter().map(|(k, v)| format!("{k}={}", encoded(v))).collect::<Vec<_>>().join("&");
    let mut response = agent()
        .post(&format!("{}/services/oauth2/token", app.login))
        .header("Content-Type", "application/x-www-form-urlencoded")
        .send(&body)
        .map_err(|_| "Salesforce can't be reached from Sepia's server. Try again.".to_string())?;
    let status = response.status().as_u16();
    let answer: Value = serde_json::from_str(&response.body_mut().read_to_string().unwrap_or_default()).unwrap_or(Value::Null);
    if !(200..300).contains(&status) {
        return Err(format!("Salesforce wouldn't give a token: {}.", plain_code(answer["error"].as_str().unwrap_or_default())));
    }
    // The token is only ever sent to the org's own Salesforce address.
    let instance = address(answer["instance_url"].as_str().unwrap_or_default(), "The org's address", Some(&SALESFORCE_HOSTS)).map_err(|_| "Salesforce named an org address that isn't its own, so nothing was kept.".to_string())?;
    let login = match (answer["refresh_token"].as_str(), answer["access_token"].as_str()) {
        (Some(refresh), _) => format!("{instance}?refresh_token={}&client_id={}&client_secret={}", encoded(refresh), encoded(&app.client_id), encoded(&app.client_secret)),
        (None, Some(access)) => format!("{instance}?access_token={}", encoded(access)),
        _ => return Err("Salesforce gave no token, so nothing was kept. Start again.".to_string()),
    };
    keep(engine, actor, &name, "salesforce", "salesforce", &login).map_err(|no| no["message"].as_str().unwrap_or_default().to_string())?;
    Ok(name)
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
