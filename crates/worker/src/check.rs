//! Checks a source before it's connected: whether its login is set, and whether the source answers with it. What comes
//! back is in Sepia's own words. A connector's error can quote the login, and a service's reply what it holds, so
//! neither is passed on: only which of a few known things went wrong.

use crate::Problem;
use crate::source::{Connectors, dsn_env};
use serde_json::{Value, json};
use std::io::Read;
use std::path::PathBuf;

pub const USAGE: &str = "  sepia-worker check-source NAME --connector CONNECTOR [--profile-stdin] [--connectors DIR] [--python COMMAND]
  with --profile-stdin, the system's profile comes on stdin, for a connector that reads what it can do from one";

/// The connectors that read a source's tables, from the connector registry. `mail` reads a mailbox and `webhook` only
/// calls out, so each signs in for its app instead.
pub fn readers() -> Vec<&'static str> {
    sepia_core::connectors::reader_names()
}

/// Things a connector says in its own words that are worth telling apart, each with its code and what to fix. Only the
/// code and fix go on; the words are matched, never quoted. In a fix, `{login}` is where the login is: its variable, or
/// the one typed or sealed in Build's Connect. `{env}` is always the variable.
pub const KNOWN: [(&str, &str, &str); 23] = [
    ("pins exactly that host and port", "private_not_pinned", "In production a source reaches a private address only once an admin pins its host and port for this source, with POST /api/manager/sources/peer. Pin it, or give the address on the internet in {login}."),
    ("which Sepia never reaches", "off_limits", "The address in {login} is a cloud's metadata service, which Sepia never reaches. Give the system's own address."),
    ("host key isn't the one in the login", "host_key_mismatch", "The SFTP server offered another host key than the login's. Check the key with whoever runs the server, then sign in again in Build's Connect."),
    ("has to use https", "needs_https", "The address in {login} has to start with https://, unless the system is on this machine."),
    ("needs a Stripe test key", "needs_test_key", "Sepia's Stripe connector only takes a test key, one starting sk_test_ or rk_test_, in {login}."),
    ("needs access_token, refresh_token, or client_id and client_secret", "incomplete_login", "Sign in to Salesforce again in Build's Connect, or give the org's address in {env} with access_token, or with client_id and client_secret."),
    ("holds characters a key can't", "bad_key", "The key in {login}, after ?key=, holds characters a key can't. Check it was copied whole."),
    ("folder isn't there", "no_folder", "Set {env} to a folder on Sepia's server that holds the files, and check Sepia may read it."),
    ("the lake refused the login", "lake_refused", "Check the credentials in {login}: they must allow listing and reading the file store."),
    ("bucket in the login isn't there", "no_bucket", "Check the bucket's name in the address in {login}, after the host."),
    ("isn't a lake Sepia may reach", "lake_off_limits", "Give the lake's own https address in {login}, not a cloud's metadata service."),
    ("needs SEPIA_ALLOW_LOCAL_SERVICES", "local_not_allowed", "A system on Sepia's own server needs SEPIA_ALLOW_LOCAL_SERVICES=1 where Sepia runs. Otherwise give its address on the network in {login}."),
    ("isn't HubSpot's own address", "not_its_host", "A HubSpot login only goes to https://api.hubapi.com: give the private app's token alone in {login}."),
    ("HubSpot refused the token", "token_refused", "Give a new private app token for HubSpot in Build's Connect, or in {env}."),
    ("'s own addresses, ending in", "not_its_host", "The login in {login} only goes to the system's own address. Give the one it shows in a browser, such as https://acme.atlassian.net for Jira or https://acme.myshopify.com for Shopify."),
    ("may not read anything Sepia reads", "nothing_allowed", "Give the app in Shopify the scopes read_customers, read_orders, read_all_orders, read_products, read_inventory and read_locations, install it again, then check again."),
    ("Snowflake has no warehouse", "no_warehouse", "Check the warehouse's name in {login}, and that the token's role may use it."),
    ("isn't a database Sepia may reach", "db_off_limits", "Give the database's own host in {login}, not a cloud's metadata service or an address no database has."),
    ("refused the login. Check the user", "login_refused", "Check the user, password and database in {login}, and that the login may connect from Sepia's server."),
    (" refused the login", "login_refused", "Check what's in {login}: a token may have run out or been taken back. Give a new one in Build's Connect, or in {env}."),
    ("certificate couldn't be verified", "tls_unverified", "The database in {login} has to offer a certificate a trusted authority signed for its host's name. Give the name the certificate is for."),
    ("ODBC Driver 18 for SQL Server isn't installed", "no_odbc_driver", "Install Microsoft's ODBC Driver 18 for SQL Server where Sepia runs, then check again."),
    // A login typed in Connect only goes to a database on the network over TLS, so a
    // database that doesn't take it is told apart from one that doesn't answer.
    ("database doesn't take TLS", "needs_tls", "The database doesn't take TLS, and Sepia only sends a login typed in Build's Connect to a database on the network over TLS. Turn TLS on in the database, or, on a network you trust, set {env} where Sepia runs to its login with ?sslmode=disable and restart Sepia."),
];

/// The most tables a check names.
const MOST_NAMES: usize = 500;

/// What to check when a source doesn't answer, by connector. `login` is where the login is, as `{login}` in `KNOWN`.
fn unanswered_fix(connector: &str, login: &str) -> String {
    match connector {
        "postgres" => format!("Check the database is up and can be reached from Sepia's server, and that the user, password and database in {login} are right and may connect."),
        "stripe" => format!("Check the key in {login} is right, and that Stripe can be reached from Sepia's server."),
        "salesforce" => format!("Check the org's address and token in {login}, and that Salesforce can be reached from Sepia's server."),
        "hubspot" => format!("Check the private app's token in {login}, that it may read contacts, companies and deals and their properties, and that api.hubapi.com can be reached from Sepia's server."),
        "shopify" => format!("Check the shop's address and the app's client ID and secret in {login}, and that the shop can be reached from Sepia's server."),
        "jira" => format!("Check the site's address, email and API token in {login}, and that the site can be reached from Sepia's server."),
        "snowflake" => format!("Check the account, database, warehouse and token in {login}, and that the account can be reached from Sepia's server."),
        "mysql" | "mssql" => format!("Check the database is up, takes TLS and can be reached from Sepia's server, and that the user, password and database in {login} are right and may connect."),
        "rest" => format!("Check the address in {login} is the system's, that it answers there, that its key is right, and that the first entity's path is one it serves."),
        "files" => format!("Check the folder in {login} is there and Sepia may read it, that a file store's address and login are right, and that the source's profile names only files inside the folder."),
        "lake" => format!("Check the file store's address in {login} is right and reachable from Sepia's server, over https."),
        _ => format!("Check the source is up and can be reached from Sepia's server, and that what's in {login} is right."),
    }
}

fn problem(code: &str, name: &str, message: String, fix: String) -> Vec<Problem> {
    vec![Problem::new(code, &format!("sources.{name}"), message, fix)]
}

/// What a connector's error says, as a code and a fix, without its words. `env` is the source's variable, and `login`
/// where its login is.
fn classify(error: &str, connector: &str, env: &str, login: &str) -> (&'static str, String) {
    for (said, code, fix) in KNOWN {
        if error.contains(said) {
            return (code, fix.replace("{env}", env).replace("{login}", login));
        }
    }
    ("no_answer", unanswered_fix(connector, login))
}

/// A folder of its own for the profile a check is given, so two checks at once can't read each other's.
fn scratch(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    std::env::temp_dir().join(format!("sepia-check-{name}-{}-{nanos}", std::process::id()))
}

/// Checks one source, and says whether it answered, whether its login can write, and how many tables it has. `typed`
/// is a login typed in Build's Connect and not sealed yet, which the manager gives as the source's variable, so what
/// goes wrong names Connect and not the variable.
pub fn check(connectors: &mut Connectors, name: &str, connector: &str, profile: Option<&str>, typed: bool) -> Result<Value, Vec<Problem>> {
    let plain = name.chars().next().is_some_and(|c| c.is_ascii_lowercase()) && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
    if !plain {
        return Err(problem("bad_source", name, "A source's name is lowercase letters, digits and underscores, starting with a letter.".to_string(), "Choose another name.".to_string()));
    }
    if !readers().contains(&connector) {
        return Err(problem("bad_connector", name, format!("There's no connector called `{connector}` that reads a source."), format!("Use one of: {}.", readers().join(", "))));
    }
    let env = dsn_env(name);
    let from_env = !typed && std::env::var_os(&env).is_some_and(|v| !v.is_empty());
    // Where the login is, as a fix says "in" it, and the login, as a message names it.
    let (login, the_login) = if from_env {
        (env.clone(), format!("the login in {env}"))
    } else if typed {
        ("the login typed in Build's Connect".to_string(), "the login typed in Build's Connect".to_string())
    } else {
        ("the login sealed in Build's Connect".to_string(), "the login sealed in Build's Connect".to_string())
    };
    if !typed && !from_env {
        match crate::logins::open(name) {
            crate::logins::Opened::Login(_) => {}
            crate::logins::Opened::Closed => {
                return Err(problem(
                    "login_sealed_elsewhere",
                    name,
                    format!("`{name}`'s login is sealed, and doesn't open with the key set where Sepia runs."),
                    format!("Set SEPIA_SECRETS_KEY to the key it was sealed with, or sign in to `{name}` again in Build's Connect."),
                ));
            }
            crate::logins::Opened::None => {
                return Err(problem(
                    "login_missing",
                    name,
                    format!("`{name}` has no login."),
                    format!("Sign in to `{name}` in Build's Connect, or set {env} to its login where Sepia runs and restart Sepia, then check again."),
                ));
            }
        }
    }
    if connector == "rest" && profile.is_none() {
        return Err(problem("no_profile", name, "The rest connector reads what it can do from the system's profile, and none was given.".to_string(), "Say which entities to read.".to_string()));
    }
    // The profile is the connector's `<system>.yaml`, so it goes in a folder of its own for this check.
    let folder = scratch(name);
    if let Some(profile) = profile {
        let written = std::fs::create_dir_all(&folder).and_then(|_| std::fs::write(folder.join(format!("{name}.yaml")), profile));
        if let Err(e) = written {
            return Err(problem("worker_failed", name, format!("The profile couldn't be written for the check: {e}"), "Check the worker may write to its temporary folder.".to_string()));
        }
        connectors.profiles = Some(folder.clone());
    }
    let outcome = (|| {
        let checked = connectors.probe(name, connector).map_err(|failed| {
            let (code, mut fix) = classify(failed["error"].as_str().unwrap_or_default(), connector, &env, &login);
            // A failure Sepia doesn't know by its words, where the probe could tell it was TLS or signing in, gets the
            // probe's plain fix for that step.
            if code == "no_answer"
                && let (Some("tls" | "sign_in"), Some(said)) = (failed["step"].as_str(), failed["fix"].as_str())
            {
                fix = format!("{said} Check {the_login}.");
            }
            problem(code, name, format!("`{name}` didn't answer with {the_login}."), fix)
        })?;
        let tables = connectors.discover(name, connector).map_err(|_| {
            problem("cannot_list", name, format!("`{name}` answered, but its tables couldn't be listed."), format!("Check {the_login} may read the list of tables."))
        })?;
        let read_only = checked["read_only"].as_bool();
        // The tables it can read, as `schema.name`, for Connect to offer to tick: those it lists columns for.
        let names: Vec<String> = tables["entities"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|e| e["columns"].as_array().is_some_and(|c| !c.is_empty()))
            .filter_map(|e| Some(format!("{}.{}", e["schema"].as_str()?, e["name"].as_str()?)))
            .take(MOST_NAMES)
            .collect();
        let mut warnings = Vec::new();
        if read_only == Some(false) {
            warnings.push("The login can write. Sepia only reads a source, but a login that can't write is safer.");
        }
        Ok(json!({
            "source": name,
            "connector": connector,
            "answered": true,
            "read_only": read_only,
            "tables": tables["entities"].as_array().map(Vec::len).unwrap_or(0),
            "names": names,
            "warnings": warnings,
        }))
    })();
    let _ = std::fs::remove_dir_all(&folder);
    outcome
}

/// `sepia-worker check-source NAME --connector CONNECTOR ...`. `None` means it couldn't be understood.
pub fn cli(args: Vec<String>) -> Option<Result<Value, Vec<Problem>>> {
    let mut args = args.into_iter();
    let name = args.next().filter(|n| !n.starts_with("--"))?;
    let (mut connector, mut from_stdin, mut typed) = (None, false, false);
    let mut path = PathBuf::from("connectors");
    let mut python = std::env::var("SEPIA_PYTHON").unwrap_or_else(|_| "python".to_string());
    while let Some(flag) = args.next() {
        match flag.as_str() {
            "--profile-stdin" => from_stdin = true,
            "--typed" => typed = true,
            "--connector" => connector = Some(args.next()?),
            "--connectors" => path = PathBuf::from(args.next()?),
            "--python" => python = args.next()?,
            _ => return None,
        }
    }
    let profile = if from_stdin {
        let mut text = String::new();
        if std::io::stdin().read_to_string(&mut text).is_err() {
            return Some(Err(problem("no_profile", &name, "The profile couldn't be read from stdin.".to_string(), "Send it as UTF-8 text.".to_string())));
        }
        Some(text)
    } else {
        None
    };
    let mut connectors = Connectors::new(python.split_whitespace().map(str::to_string).collect(), path, None);
    Some(check(&mut connectors, &name, &connector?, profile.as_deref(), typed))
}

#[cfg(test)]
mod tests {
    use super::classify;

    #[test]
    fn a_connectors_words_are_matched_never_passed_on() {
        let (code, fix) = classify("RestError: the address has to use https", "rest", "SEPIA_SOURCE_X_DSN", "SEPIA_SOURCE_X_DSN");
        assert_eq!(code, "needs_https");
        assert!(fix.contains("SEPIA_SOURCE_X_DSN"), "{fix}");
        // A login typed in Connect is named as that, and a fix that only a variable can make still names the variable.
        let (code, fix) = classify("RestError: the address has to use https", "rest", "SEPIA_SOURCE_X_DSN", "the login typed in Build's Connect");
        assert_eq!(code, "needs_https");
        assert!(fix.contains("in the login typed in Build's Connect") && !fix.contains("SEPIA_SOURCE_X_DSN"), "{fix}");
        let (code, fix) = classify("DatabaseError: the database doesn't take TLS, and the login asks for it", "postgres", "SEPIA_SOURCE_ERP_DSN", "the login typed in Build's Connect");
        assert_eq!(code, "needs_tls");
        assert!(fix.contains("SEPIA_SOURCE_ERP_DSN") && fix.contains("sslmode=disable"), "{fix}");
        // Anything else is only "it didn't answer", whatever it quoted.
        let (code, fix) = classify("OperationalError: password authentication failed for user \"rosa\" at host 10.0.0.4", "postgres", "SEPIA_SOURCE_ERP_DSN", "SEPIA_SOURCE_ERP_DSN");
        assert_eq!(code, "no_answer");
        assert!(!fix.contains("rosa") && !fix.contains("10.0.0.4"), "{fix}");
    }

    #[test]
    fn every_code_a_connector_can_be_told_apart_by_reaches_connect() {
        // The manager passes on only the codes it knows, and shows anything else as a check that couldn't be made, so
        // a fix written here would never be seen.
        for (_, code, _) in super::KNOWN {
            assert!(sepia_engine::manager::CHECK_SAYS.contains(&code), "{code} is missing from the manager's CHECK_SAYS");
        }
    }
}
