//! A file store: S3-compatible buckets, WebDAV, Google Drive, or OneDrive, which the `lake`
//! connector lists. What its files say is read one file at a time, by `reading` for search and here when someone opens
//! one.
//!
//! - **Where its login may go.** Before a lake's connector starts, for a sync, a check, an opening or a write, its
//!   address is checked with `sepia_gateway::hosts`: https, and never a cloud's metadata service, or this machine only
//!   when the operator says so with `SEPIA_ALLOW_LOCAL_SERVICES=1`. The connector sends its token or signature only in
//!   a request's headers, to that host, and follows no redirect, so the login only ever reaches that address. A link
//!   Drive gives for one file is followed only on that same host.
//! - **Opening one file** (`sepia-worker open-file`), which the engine asks for once its guard has let someone open a
//!   record of the lake. The file's path comes on stdin, never as an argument, and what comes back is its text
//!   as the document engine reads it, and with `--raw`, its bytes in a file for the engine to stream. Nothing makes or
//!   passes on a presigned or direct link to the lake.
//!
//! Nothing here says the login, the lake's address or what a file holds: a refusal says what to fix, in Sepia's words.

use crate::Problem;
use crate::source::{Connectors, dsn_env};
use sepia_gateway::hosts;
use serde_json::{Value, json};
use std::io::Read;
use std::path::PathBuf;

/// The connector that reads a lake.
pub const CONNECTOR: &str = "lake";

pub const USAGE: &str = "  sepia-worker open-file MODEL_DIR --source SOURCE [--raw FILE] [--connectors DIR] [--python COMMAND]
  the file's path comes on stdin as {\"path\": \"...\"}; prints its text as the document engine reads it, and with --raw
  writes its bytes to FILE";

/// A source's login, where the connector will find it: its variable, which wins, or the login sealed in Connect.
fn login_of(source: &str) -> Option<String> {
    if let Some(given) = std::env::var(dsn_env(source)).ok().filter(|v| !v.trim().is_empty()) {
        return Some(given);
    }
    match crate::logins::open(source) {
        crate::logins::Opened::Login(login) => Some(login),
        _ => None,
    }
}

/// Why a lake's connector mustn't start with the login it would be given, if it mustn't. A source that isn't a lake,
/// or has no login yet, is for the connector to answer.
pub fn refused(source: &str, connector: &str) -> Option<String> {
    if connector != CONNECTOR {
        return None;
    }
    let login = login_of(source)?;
    refused_address(&login).or_else(|| {
        // In production, a private address only once it's pinned for this source.
        let (host, port) = address_of(&login)?;
        hosts::source_refused(&host, port, crate::logins::peer(source).as_ref(), hosts::in_production())
    })
}

/// A lake login's host and port: an https or http store's, or an SFTP server's.
fn address_of(login: &str) -> Option<(String, u16)> {
    let base = login.trim().split(['?', '#']).next().unwrap_or_default();
    if let Some(rest) = base.strip_prefix("sftp://") {
        let address = hosts::parse(&format!("https://{rest}"))?;
        return Some((address.host, address.port.unwrap_or(22)));
    }
    let address = hosts::parse(base)?;
    Some((address.host.clone(), address.port.unwrap_or(if address.https { 443 } else { 80 })))
}

/// The same, for a login.
pub fn refused_address(login: &str) -> Option<String> {
    let base = login.trim().split(['?', '#']).next().unwrap_or_default();
    // An SFTP server: its host is checked as any lake's, and its login goes over SSH, to the host key it names.
    if let Some(rest) = base.strip_prefix("sftp://") {
        let Some(address) = hosts::parse(&format!("https://{rest}")) else {
            return Some("an SFTP login is the server's sftp:// address with its user, password and host key after ?, and no name or password in the address".to_string());
        };
        if hosts::is_local(&address.host) {
            return (!hosts::local_allowed()).then(|| format!("a lake on this machine needs {}=1 where Sepia runs", hosts::ALLOW_LOCAL));
        }
        let port = address.port.unwrap_or(22);
        if hosts::is_off_limits(&address.host) || hosts::resolves_off_limits(&address.host, port) {
            return Some("the login's address isn't a lake Sepia may reach: it's a cloud's metadata service or an address no lake has".to_string());
        }
        return None;
    }
    let Some(address) = hosts::parse(base) else {
        return Some("the file store's login has to be its https address with credentials after ?, such as https://ENDPOINT/BUCKET?key=...&secret=..., and no name or password in the address".to_string());
    };
    if hosts::is_local(&address.host) {
        return (!hosts::local_allowed()).then(|| format!("a lake on this machine needs {}=1 where Sepia runs", hosts::ALLOW_LOCAL));
    }
    if !address.https {
        return Some("the address has to use https, unless the lake is on this machine".to_string());
    }
    let port = address.port.unwrap_or(443);
    if hosts::is_off_limits(&address.host) || hosts::resolves_off_limits(&address.host, port) {
        return Some("the login's address isn't a lake Sepia may reach: it's a cloud's metadata service or an address no lake has".to_string());
    }
    None
}

/// Takes every part of a login out of what a connector said, in case a library quoted one.
fn scrubbed(said: &str, login: Option<&str>) -> String {
    let Some(login) = login else { return said.to_string() };
    let mut parts: Vec<String> = vec![login.trim().to_string()];
    let (base, query) = login.trim().split_once('?').unwrap_or((login.trim(), ""));
    parts.push(base.to_string());
    if let Some((host, _)) = address_of(login) {
        parts.push(host);
    }
    parts.extend(query.split('&').filter_map(|pair| pair.split_once('=').map(|(_, v)| v.to_string())));
    parts.retain(|p| p.len() >= 4);
    parts.sort_by_key(|p| std::cmp::Reverse(p.len()));
    let mut out = said.to_string();
    for part in parts {
        out = out.replace(&part, "…");
    }
    out
}

fn problem(code: &str, source: &str, message: impl Into<String>, fix: impl Into<String>) -> Vec<Problem> {
    vec![Problem::new(code, &format!("sources.{source}"), message, fix)]
}

/// Opens one file of a lake source, as the engine asks once its guard has let someone through.
pub fn open(connectors: &Connectors, model: &std::path::Path, source: &str, path: &str, raw: Option<&std::path::Path>) -> Result<Value, Vec<Problem>> {
    let inputs = sepia_ontology::read_dir(model).map_err(|e| problem("cannot_read", source, format!("Can't read the model: {e}"), "Point at the live model's folder."))?;
    let compiled = sepia_ontology::compile_full(&inputs).map_err(|_| problem("model_broken", source, "The live model doesn't compile, so nothing was opened.", "Fix the model in Build, then open the file again."))?;
    let connector = compiled.bindings.as_ref().and_then(|b| b.sources.get(source)).map(|s| s.connector.clone());
    let Some(connector) = connector else {
        return Err(problem("unknown_source", source, format!("The model reads no source called `{source}`."), "Open a record that comes from a lake the model reads."));
    };
    if connector != CONNECTOR {
        return Err(problem("not_a_lake", source, format!("`{source}` isn't a data lake, so it has no files to open."), "Only records read from a lake, such as files, can be opened."));
    }
    open_in(connectors, source, &connector, path, raw)
}

/// Opens one file of a source whose connector is known to be the lake's, for the engine once its guard has let someone
/// through, or to be read for search (`reading`).
pub fn open_in(connectors: &Connectors, source: &str, connector: &str, path: &str, raw: Option<&std::path::Path>) -> Result<Value, Vec<Problem>> {
    let env = dsn_env(source);
    if let Some(why) = refused(source, connector) {
        return Err(problem("lake_refused", source, format!("Nothing was opened: {why}."), format!("Fix the login in {env}, or sign in to `{source}` again in Build's Connect.")));
    }
    let login = login_of(source);
    if login.is_none() {
        return Err(problem("login_missing", source, format!("`{source}` has no login, so nothing was opened."), format!("Sign in to `{source}` in Build's Connect, or set {env} where Sepia runs.")));
    }
    let answer = connectors.stream(source, connector, path, raw).map_err(|said| {
        let said = scrubbed(&said, login.as_deref());
        // The lake's own words are Sepia's; anything else is only its kind.
        let message = said.strip_prefix("LakeError: ").map(|m| format!("The file couldn't be opened: {m}.")).unwrap_or_else(|| "The file couldn't be opened.".to_string());
        // Which it was, so a screen can say what to do: the login, a file that's gone, or anything else.
        let code = if message.contains("refused the login") || message.contains("isn't a lake Sepia may reach") {
            "lake_refused"
        } else if message.contains("no file at that path") {
            "not_in_lake"
        } else if message.contains("larger than") {
            "too_big"
        } else {
            "not_opened"
        };
        problem(code, source, message, format!("Check `{source}` answers with the login in {env}, and sync again if the file has moved."))
    })?;
    let mut answer: Value = serde_json::from_str(&scrubbed(&answer.to_string(), login.as_deref())).unwrap_or(answer);
    if let Some(map) = answer.as_object_mut() {
        map.remove("ok");
    }
    Ok(answer)
}

/// `sepia-worker open-file MODEL_DIR --source SOURCE ...`, with `{"path": ...}` on stdin. `None` means it couldn't be
/// understood.
pub fn cli(args: Vec<String>) -> Option<Result<Value, Vec<Problem>>> {
    let mut args = args.into_iter();
    let model = PathBuf::from(args.next().filter(|m| !m.starts_with("--"))?);
    let (mut source, mut raw) = (None, None);
    let mut path = PathBuf::from("connectors");
    let mut python = std::env::var("SEPIA_PYTHON").unwrap_or_else(|_| "python".to_string());
    while let Some(flag) = args.next() {
        let value = args.next()?;
        match flag.as_str() {
            "--source" => source = Some(value),
            "--raw" => raw = Some(PathBuf::from(value)),
            "--connectors" => path = PathBuf::from(value),
            "--python" => python = value,
            "--store" => crate::logins::use_store(&value),
            _ => return None,
        }
    }
    let source = source?;
    let mut given = String::new();
    if std::io::stdin().read_to_string(&mut given).is_err() {
        return Some(Err(problem("no_path", &source, "No file was named.", "Send {\"path\": ...} on stdin.")));
    }
    let Some(file) = serde_json::from_str::<Value>(&given).ok().and_then(|v| v["path"].as_str().map(str::to_string)) else {
        return Some(Err(problem("no_path", &source, "No file was named.", "Send {\"path\": ...} on stdin.")));
    };
    let connectors = Connectors::new(python.split_whitespace().map(str::to_string).collect(), path, Some(model.join("connectors")));
    Some(open(&connectors, &model, &source, &file, raw.as_deref()).map(|answer| json!(answer)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lakes_address_is_checked_before_its_keys_go_anywhere() {
        assert_eq!(refused_address("https://s3.eu-central-1.amazonaws.com/share?key=a&secret=b"), None);
        for login in [
            "http://lake.example.com/share?key=a&secret=b",
            "https://169.254.169.254/share?key=a&secret=b",
            "https://metadata.google.internal/share?key=a&secret=b",
            "https://user:pw@lake.example.com/share",
            "ftp://lake.example.com/share",
        ] {
            assert!(refused_address(login).is_some(), "{login}");
        }
        let said = scrubbed("refused https://lake.example.com/share?key=AKIA123&secret=hunter22 at lake.example.com with hunter22", Some("https://lake.example.com/share?key=AKIA123&secret=hunter22"));
        for part in ["AKIA123", "hunter22", "lake.example.com"] {
            assert!(!said.contains(part), "{said}");
        }
    }
}
