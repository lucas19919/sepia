//! Email: the server Sepia sends through, and the mailbox it reads.

use super::*;
use crate::actors::Actor;
use crate::engine::Engine;
use crate::{mail, teams};
use sepia_gateway::{hosts, sealed};
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::time::Duration;

// Email

/// A mail server found for an address: who runs it, and how to send through it.
#[derive(Debug, Clone, PartialEq)]
pub struct MailServer {
    pub provider: String,
    pub host: String,
    pub port: u16,
    /// `starttls`, `tls`, or `none` for a server on this machine.
    pub security: String,
    /// How it was found, for the step's result.
    pub found: String,
}

/// The servers of providers known by the domain of an address, without asking anyone.
pub fn known_server(domain: &str) -> Option<MailServer> {
    let (provider, host) = match domain {
        "gmail.com" | "googlemail.com" => ("Google", "smtp.gmail.com"),
        "outlook.com" | "hotmail.com" | "live.com" | "msn.com" => ("Microsoft", "smtp-mail.outlook.com"),
        "icloud.com" | "me.com" | "mac.com" => ("iCloud", "smtp.mail.me.com"),
        "yahoo.com" => ("Yahoo", "smtp.mail.yahoo.com"),
        _ => return None,
    };
    Some(MailServer { provider: provider.to_string(), host: host.to_string(), port: 587, security: "starttls".to_string(), found: format!("{provider}, found from the address") })
}

/// A server given as `host` or `host:port`.
fn given_server(text: &str) -> Result<MailServer, Value> {
    let (host, port) = match text.rsplit_once(':') {
        Some((h, p)) => (h.to_string(), p.parse::<u16>().map_err(|_| no("bad_field", "That port isn't a number.", "Give the server as mail.acme.example, or mail.acme.example:587."))?),
        None => (text.to_string(), 587),
    };
    if host.is_empty() || !host.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-') {
        return Err(no("bad_field", "That isn't a server's name.", "Give the server as mail.acme.example, or mail.acme.example:587."));
    }
    let local = hosts::is_local(&host);
    if local && !hosts::local_allowed() {
        return Err(no("local", "A mail server on this machine isn't allowed here.", "Give the firm's mail server."));
    }
    let security = if local { "none" } else if port == 465 { "tls" } else { "starttls" };
    Ok(MailServer { provider: host.clone(), host: host.clone(), port, security: security.to_string(), found: format!("{host}, as given") })
}

/// Finds the mail server for an address: a known provider, Microsoft 365 for a domain Microsoft knows, the domain's
/// own published settings, or the usual names under it.
fn find_server(domain: &str) -> Option<MailServer> {
    if let Some(known) = known_server(domain) {
        return Some(known);
    }
    if tenant_of(teams::DEFAULT_LOGIN, domain).is_ok() {
        return Some(MailServer { provider: "Microsoft 365".to_string(), host: "smtp.office365.com".to_string(), port: 587, security: "starttls".to_string(), found: "Microsoft 365, found from the address".to_string() });
    }
    if let Ok(answer) = agent().get(&format!("https://autoconfig.{domain}/mail/config-v1.1.xml")).call().map(|mut r| r.body_mut().read_to_string().unwrap_or_default()) {
        if let Some(server) = autoconfig(&answer, domain) {
            return Some(server);
        }
    }
    for name in [format!("smtp.{domain}"), format!("mail.{domain}")] {
        let reachable = (name.as_str(), 587).to_socket_addrs().ok().and_then(|mut a| a.next()).is_some_and(|a| TcpStream::connect_timeout(&a, Duration::from_secs(5)).is_ok());
        if reachable {
            return Some(MailServer { provider: name.clone(), host: name.clone(), port: 587, security: "starttls".to_string(), found: format!("{name}, found from the address") });
        }
    }
    None
}

/// The outgoing server a domain publishes in Thunderbird's format.
pub(super) fn autoconfig(xml: &str, domain: &str) -> Option<MailServer> {
    let outgoing = &xml[xml.find("<outgoingServer type=\"smtp\"")?..];
    let field = |name: &str| -> Option<String> {
        let start = outgoing.find(&format!("<{name}>"))? + name.len() + 2;
        let end = outgoing[start..].find('<')? + start;
        Some(outgoing[start..end].trim().to_string())
    };
    let host = field("hostname")?.replace("%EMAILDOMAIN%", domain);
    if !host.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-') {
        return None;
    }
    let port = field("port")?.parse().ok()?;
    let security = if field("socketType").as_deref() == Some("SSL") { "tls" } else { "starttls" };
    Some(MailServer { provider: host.clone(), host, port, security: security.to_string(), found: format!("{domain}'s mail server, found from the address") })
}

pub(super) fn base64(bytes: &[u8]) -> String {
    const ABC: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let n = (chunk[0] as u32) << 16 | (*chunk.get(1).unwrap_or(&0) as u32) << 8 | *chunk.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(ABC[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// Signs in to a mail server as the mailbox and leaves, sending nothing. A refusal says what went wrong without
/// anything the server said, which can quote the address.
pub fn smtp_check(server: &MailServer, user: &str, password: &str) -> Result<(), String> {
    let address = (server.host.as_str(), server.port).to_socket_addrs().ok().and_then(|mut a| a.next()).ok_or_else(|| format!("{} couldn't be found.", server.host))?;
    // The address it's sent to, as its name resolved, is checked, so no name can lead the password somewhere else.
    if hosts::is_off_limits(&server.host) || hosts::off_limits_ip(address.ip()) {
        return Err(format!("{} isn't a mail server Sepia may send a password to: it's a cloud's metadata service, or an address no mail server has.", server.host));
    }
    let tcp = TcpStream::connect_timeout(&address, Duration::from_secs(15)).map_err(|_| format!("{} can't be reached from Sepia's server.", server.host))?;
    let _ = tcp.set_read_timeout(Some(Duration::from_secs(15)));
    let tls = |tcp: TcpStream| -> Result<crate::socket::Conn, String> {
        let roots = rustls::RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        let config = rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()
            .map_err(|_| "TLS couldn't be set up.".to_string())?
            .with_root_certificates(roots)
            .with_no_client_auth();
        let name = rustls::pki_types::ServerName::try_from(server.host.clone()).map_err(|_| "The server's name can't be checked.".to_string())?;
        let client = rustls::ClientConnection::new(Arc::new(config), name).map_err(|_| "TLS couldn't be set up.".to_string())?;
        Ok(crate::socket::Conn::Tls(Box::new(rustls::StreamOwned::new(client, tcp))))
    };
    let mut conn = if server.security == "tls" { tls(tcp)? } else { crate::socket::Conn::Plain(tcp) };
    fn reply(conn: &mut crate::socket::Conn) -> Result<u16, String> {
        let mut line = Vec::new();
        loop {
            let mut byte = [0u8; 1];
            if conn.read(&mut byte).map_err(|_| "The mail server stopped answering.".to_string())? == 0 {
                return Err("The mail server closed the connection.".to_string());
            }
            if byte[0] == b'\n' {
                let text = String::from_utf8_lossy(&line).to_string();
                if text.len() >= 4 && text.as_bytes()[3] == b'-' {
                    line.clear();
                    continue;
                }
                return text.get(..3).and_then(|c| c.parse().ok()).ok_or_else(|| "The mail server's answer couldn't be read.".to_string());
            }
            if line.len() < 4096 {
                line.push(byte[0]);
            }
        }
    }
    let say = |conn: &mut crate::socket::Conn, text: &str| -> Result<u16, String> {
        conn.write_all(format!("{text}\r\n").as_bytes()).map_err(|_| "The mail server stopped answering.".to_string())?;
        conn.flush().map_err(|_| "The mail server stopped answering.".to_string())?;
        reply(conn)
    };
    if reply(&mut conn)? != 220 {
        return Err("The mail server wouldn't talk to Sepia.".to_string());
    }
    if say(&mut conn, "EHLO sepia")? != 250 {
        return Err("The mail server wouldn't talk to Sepia.".to_string());
    }
    if server.security == "starttls" {
        if say(&mut conn, "STARTTLS")? != 220 {
            return Err("The mail server won't use TLS, so Sepia won't send it a password.".to_string());
        }
        let crate::socket::Conn::Plain(tcp) = conn else { return Err("TLS couldn't be set up.".to_string()) };
        conn = tls(tcp)?;
        if say(&mut conn, "EHLO sepia")? != 250 {
            return Err("The mail server wouldn't talk to Sepia over TLS.".to_string());
        }
    }
    let plain = base64(format!("\0{user}\0{password}").as_bytes());
    let signed_in = say(&mut conn, &format!("AUTH PLAIN {plain}"))?;
    let _ = say(&mut conn, "QUIT");
    if signed_in != 235 {
        return Err("The mail server didn't take the address and password.".to_string());
    }
    Ok(())
}

/// The model's mail system: the profile whose `send` takes `to`, `subject` and `text`.
fn mail_system(engine: &Engine<'_>) -> Option<(String, String)> {
    engine.compiled.profiles.iter().find(|(_, p)| p.operations.get("send").is_some_and(|op| ["to", "subject", "text"].iter().all(|k| op.params.contains_key(*k)))).map(|(name, p)| (name.clone(), p.level.clone()))
}

fn email_parts(fields: &Value) -> Result<(String, String), Value> {
    let address = typed(fields, "address", "Address")?.unwrap_or_default().to_lowercase();
    if !mail::is_address(&address) {
        return Err(no("bad_field", "That isn't an email address.", "Give Sepia's own mailbox, such as finance@acme.example."));
    }
    let domain = address.rsplit_once('@').map(|(_, d)| d.to_string()).unwrap_or_default();
    Ok((address, domain))
}

pub(super) fn check_email(engine: &mut Engine<'_>, fields: &Value) -> Result<(Value, String), Value> {
    let Some((system, level)) = mail_system(engine) else {
        return Err(no("no_mail_system", "This model has no mail system, so Sepia can't send mail yet.", "Add a mail profile to the model's connectors in Build, then come back."));
    };
    let (address, domain) = email_parts(fields)?;
    let password = typed(fields, "password", "Password")?.ok_or_else(|| no("missing_field", "Give the mailbox's password.", "It's the password Sepia's mailbox signs in with."))?;
    let server = match typed(fields, "server", "Mail server")? {
        Some(given) => given_server(given)?,
        None => find_server(&domain).ok_or_else(|| no("no_server", format!("Sepia couldn't find the mail server for {domain}."), "Give the mail server's name below, such as mail.acme.example."))?,
    };
    crate::logins::mail_server_refused(engine, &system, &server.host, server.port)?;
    smtp_check(&server, &address, password).map_err(|why| no("refused", why, "Check the address and password, or give the mail server below."))?;
    let login = format!("smtp://{}:{}@{}:{}?security={}&from={}", encoded(&address), encoded(password), server.host, server.port, server.security, encoded(&address));
    Ok((json!({ "line": server.found, "system": system, "level": level, "address": address }), login))
}

pub(super) fn on_email(engine: &mut Engine<'_>, actor: &Actor, body: &Value) -> Result<Value, Value> {
    let fields = &body["fields"];
    let system = mail_system(engine).map(|(s, _)| s).unwrap_or_default();
    if crate::sources::login_set(&system) {
        return Err(no("variable_set", format!("{} is set where Sepia runs, and it wins over a mailbox given here.", crate::sources::dsn_env(&system)), "Remove it where Sepia runs to give the mailbox here."));
    }
    if let Err(why) = sealed::Key::from_env() {
        return Err(no("no_secrets_key", why.message(), sealed::HOW_TO_SET));
    }
    let (found, login) = check_email(engine, fields)?;
    let origin = origin(body)?;
    let ceiling = ceiling_of(engine, &body["choices"])?;
    crate::logins::seal_login(engine, actor, &system, "mail", "typed", &login)?;
    let hour = body["choices"]["digest_hour"].as_i64().filter(|h| (0..24).contains(h)).unwrap_or(7);
    let compartments: Vec<String> = ceiling.compartments.iter().cloned().collect();
    mail::set_config(engine, &json!({ "system": system, "app_url": origin, "digest_hour": hour, "compartments": compartments })).map_err(|why| no("refused", why, "Check the choices, then turn it on again."))?;
    engine.client.execute("UPDATE sepia.settings SET value = value || jsonb_build_object('found', $1::jsonb) WHERE key = 'mail'", &[&json!({ "line": found["line"], "address": found["address"] })]).ok();
    Ok(json!({ "on": "email", "line": found["line"] }))
}

// The firm's mailbox (Email)

/// The mail system an app keeps as threads, such as the Email app's mailbox: a mail profile a thread type's actions
/// send through. Its login is given here, apart from Sepia's own mailbox above.
pub(super) fn thread_mailbox(engine: &Engine<'_>) -> Option<(String, String)> {
    let ont = &engine.compiled.ontology;
    let threads: Vec<&sepia_ontology::model::ObjectType> = ont.object_types.iter().filter(|(ty, _)| sepia_schema::apps::is_a_thread(ont, ty)).map(|(_, t)| t).collect();
    let mut found: Vec<(String, String)> = engine
        .compiled
        .profiles
        .iter()
        .filter(|(_, p)| p.connector_type == "mail")
        .filter(|(name, _)| {
            threads.iter().any(|t| t.actions.values().any(|a| a.effects.iter().any(|e| matches!(e, sepia_ontology::model::Effect::Call { system, .. } if system == *name))))
        })
        .map(|(name, p)| (name.clone(), p.level.clone()))
        .collect();
    found.sort();
    found.into_iter().next()
}

/// Where a provider known by the SMTP server it was found at reads its mail over IMAP, if not on the same server.
pub(super) fn imap_host_for(smtp_host: &str) -> String {
    match smtp_host {
        "smtp.gmail.com" => "imap.gmail.com".to_string(),
        "smtp-mail.outlook.com" | "smtp.office365.com" => "outlook.office365.com".to_string(),
        "smtp.mail.me.com" => "imap.mail.me.com".to_string(),
        "smtp.mail.yahoo.com" => "imap.mail.yahoo.com".to_string(),
        other => match other.strip_prefix("smtp.") {
            Some(rest) => format!("imap.{rest}"),
            None => other.to_string(),
        },
    }
}

/// Why a mail server may not be sent a mailbox's password, if it may not: a cloud's metadata service, by its name, its
/// address or what its name resolves to, answers with the machine's own keys, and no mail server is there.
pub(super) fn mail_host_refused(host: &str, port: u16) -> Option<Value> {
    (hosts::is_off_limits(host) || hosts::resolves_off_limits(host, port))
        .then(|| no("not_a_mail_server", "That isn't a mail server Sepia may send a password to: it's a cloud's metadata service, or an address no mail server has.", "Give the firm's mail server, such as mail.acme.example."))
}

/// A mail server that speaks JMAP, such as Stalwart: its host and port, and the scheme it's reached with.
pub(super) struct JmapServer {
    host: String,
    port: u16,
    https: bool,
}

/// Whether the server speaks JMAP for this mailbox: its session, read with the mailbox's login, offers mail and
/// sending, and names only its own host to call. `None` if it doesn't answer as a JMAP server would, and a refusal if
/// it does and won't take the login. Only the server's own host is ever sent the login, once `may_reach` allows it.
pub(super) fn jmap_server(given: &str, user: &str, password: &str, may_reach: impl FnOnce(&str, u16) -> Result<(), Value>) -> Result<Option<JmapServer>, Value> {
    let (host, port) = match given.rsplit_once(':') {
        Some((h, p)) => (h.to_lowercase(), p.parse::<u16>().ok()),
        None => (given.to_lowercase(), None),
    };
    let local = hosts::is_local(&host) && hosts::local_allowed();
    let https = !local;
    let port = port.unwrap_or(if https { 443 } else { 80 });
    if let Some(no) = mail_host_refused(&host, port) {
        return Err(no);
    }
    may_reach(&host, port)?;
    let origin = format!("{}://{host}:{port}", if https { "https" } else { "http" });
    let headers = [("Authorization", format!("Basic {}", base64(format!("{user}:{password}").as_bytes())))];
    for path in ["/.well-known/jmap", "/jmap/session"] {
        let Ok(answer) = call("GET", &format!("{origin}{path}"), &headers, None, "The mail server") else {
            return Ok(None);
        };
        if answer.status == 401 || answer.status == 403 {
            return Err(no("refused", "The mail server didn't take the address and password.", "Check the address and password, or give the user it signs in with."));
        }
        if !answer.ok() || !answer.body["capabilities"].get("urn:ietf:params:jmap:mail").is_some_and(|c| !c.is_null()) {
            continue;
        }
        if answer.body["capabilities"].get("urn:ietf:params:jmap:submission").is_none() {
            return Err(no("no_sending", "The mail server reads mail over JMAP but won't send it.", "Turn on JMAP submission for the account on the mail server, then check again."));
        }
        // An address on the session's own host may be given from its path.
        let given_api = answer.body["apiUrl"].as_str().unwrap_or_default();
        let api = if given_api.starts_with('/') && !given_api.starts_with("//") { format!("{origin}{given_api}") } else { given_api.to_string() };
        let named = hosts::parse(&api).filter(|a| a.host == host && a.https == https && a.port.unwrap_or(if a.https { 443 } else { 80 }) == port);
        if named.is_none() {
            return Err(no("not_its_host", "The mail server's JMAP session names another host to call, so Sepia sent it nothing.", "Set the mail server's public address to its own host, then check again."));
        }
        return Ok(Some(JmapServer { host, port, https }));
    }
    Ok(None)
}

/// Asks Gmail or Microsoft 365 whose mailbox an access token opens: its address, as the account has it, and where the
/// mail connector reaches it, `gmails://host` or `m365s://host`. The token only goes to the provider's own host.
pub(crate) fn api_mailbox(kind: &str, fields: &Value, token: &str) -> Result<(String, String), Value> {
    let (who, scheme, base, own, path, needs) = if kind == "gmail" {
        ("Gmail", "gmail", "https://gmail.googleapis.com", ".googleapis.com", "/gmail/v1/users/me/profile", "is valid and has the Gmail scopes gmail.readonly and gmail.send")
    } else {
        ("Microsoft 365", "m365", "https://graph.microsoft.com", ".microsoft.com", "/v1.0/me", "is valid and has the permissions User.Read, Mail.Read, Mail.Send and Calendars.Read")
    };
    let api = api_base(fields, "api_url", base, &[own])?;
    let answer = call("GET", &format!("{api}{path}"), &[("Authorization", format!("Bearer {token}"))], None, who)?;
    if answer.status == 401 || answer.status == 403 {
        return Err(no("refused", format!("{who} refused the access token."), format!("Check the token {needs}.")));
    }
    if !answer.ok() {
        return Err(no("refused", format!("{who} answered {}.", answer.status), "Try again in a minute."));
    }
    let address = ["emailAddress", "mail", "userPrincipalName"].iter().filter_map(|f| answer.body[*f].as_str()).find(|a| a.contains('@') && a.len() <= 320 && a.chars().all(|c| c.is_ascii_graphic()));
    let address = address.ok_or_else(|| no("refused", format!("{who} named no mailbox for this account."), "Sign in with an account that has a mailbox."))?.to_lowercase();
    let parsed = hosts::parse(&api).ok_or_else(|| no("bad_address", format!("{who}'s address couldn't be read."), "Leave the address empty to use its own."))?;
    let port = parsed.port.map(|p| format!(":{p}")).unwrap_or_default();
    Ok((address, format!("{scheme}{}://{}{port}", if parsed.https { "s" } else { "" }, parsed.host)))
}

/// Checks the firm's mailbox signs in, and gives the login to seal (without requiring Email to be installed yet).
/// A server that speaks JMAP, such as Stalwart, is read and sent through over JMAP; any other sends over SMTP and is
/// read over IMAP, on the provider's IMAP server unless one is given. `kind` may say `jmap` or `smtp` to skip trying
/// the other. Nothing in a refusal quotes what was typed.
pub(crate) fn check_mailbox_fields(engine: &mut Engine<'_>, source: &str, preset: Option<&str>, fields: &Value) -> Result<(Value, String), Value> {
    if preset == Some("gmail") {
        let (address, _) = email_parts(fields)?;
        let token = typed(fields, "token", "Access token")?.ok_or_else(|| no("missing_field", "Give the Gmail access token.", "Paste an OAuth access token with Gmail read/send scope."))?;
        let (_, at) = api_mailbox("gmail", fields, token)?;
        let login = format!("{at}?access_token={}&from={}", encoded(token), encoded(&address));
        return Ok((json!({ "line": format!("Gmail ({address})"), "address": address, "kind": "gmail" }), login));
    }
    if preset == Some("m365") {
        let (address, _) = email_parts(fields)?;
        let token = typed(fields, "token", "Access token")?.ok_or_else(|| no("missing_field", "Give the Microsoft 365 access token.", "Paste an OAuth access token with the Mail.Read, Mail.Send and Calendars.Read permissions."))?;
        let (_, at) = api_mailbox("m365", fields, token)?;
        let login = format!("{at}?access_token={}&from={}", encoded(token), encoded(&address));
        return Ok((json!({ "line": format!("Microsoft 365 ({address})"), "address": address, "kind": "m365" }), login));
    }
    let (address, domain) = email_parts(fields)?;
    let password = typed(fields, "password", "Password")?.ok_or_else(|| no("missing_field", "Give the mailbox's password.", "It's the password the firm's mailbox signs in with. An app password works where the provider asks for one."))?;
    let kind = typed(fields, "kind", "Kind")?.or(preset).unwrap_or("any");
    if !["any", "jmap", "smtp"].contains(&kind) {
        return Err(no("bad_field", "That isn't a kind of mail server Sepia reads.", "Leave it out, or give jmap or smtp."));
    }
    // A provider Sepia knows by name speaks IMAP and SMTP. Any other server is asked whether it speaks JMAP first.
    if kind != "smtp" && (kind == "jmap" || known_server(&domain).is_none()) {
        let given = typed(fields, "server", "Mail server")?.map(str::to_string).or_else(|| find_server(&domain).map(|s| s.host));
        let Some(given) = given else {
            return Err(no("no_server", format!("Sepia couldn't find the mail server for {domain}."), "Give the mail server's name below, such as mail.acme.example."));
        };
        if !given.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == ':') {
            return Err(no("bad_field", "That isn't a server's name.", "Give the server as mail.acme.example, or mail.acme.example:443."));
        }
        if hosts::is_local(given.rsplit_once(':').map(|(h, _)| h).unwrap_or(&given)) && !hosts::local_allowed() {
            return Err(no("local", "A mail server on this machine isn't allowed here.", "Give the firm's mail server."));
        }
        let user = typed(fields, "user", "User")?.unwrap_or(&address).to_string();
        let asked = match jmap_server(&given, &user, password, |host, port| crate::logins::mail_server_refused(engine, source, host, port)) {
            // One pinned for sending isn't asked on another port whether it speaks JMAP too.
            Err(no) if kind != "jmap" && no["error"] == "private_not_pinned" => None,
            answered => answered?,
        };
        match asked {
            Some(server) => {
                let login = format!(
                    "{}://{}:{}@{}:{}?from={}",
                    if server.https { "jmaps" } else { "jmap" },
                    encoded(&user),
                    encoded(password),
                    server.host,
                    server.port,
                    encoded(&address)
                );
                return Ok((json!({ "line": format!("{}, over JMAP", server.host), "address": address, "kind": "jmap" }), login));
            }
            None if kind == "jmap" => {
                return Err(no("no_jmap", "That mail server doesn't speak JMAP.", "Leave the kind out, so Sepia sends over SMTP and reads over IMAP."));
            }
            None => {}
        }
    }
    let server = match typed(fields, "server", "Mail server")? {
        Some(given) => given_server(given)?,
        None => find_server(&domain).ok_or_else(|| no("no_server", format!("Sepia couldn't find the mail server for {domain}."), "Give the mail server's name below, such as mail.acme.example."))?,
    };
    let (imap_host, imap_port) = match typed(fields, "imap_server", "IMAP server")? {
        Some(given) => {
            let imap = given_server(given)?;
            let port = if given.contains(':') { imap.port } else if imap.security == "none" { 143 } else { 993 };
            (imap.host, port)
        }
        None => (imap_host_for(&server.host), 993),
    };
    if let Some(no) = mail_host_refused(&imap_host, imap_port) {
        return Err(no);
    }
    let imap_security = if hosts::is_local(&imap_host) && hosts::local_allowed() { "none" } else { "tls" };
    // Most mailboxes sign in with their address; some with a name of their own.
    let user = typed(fields, "user", "User")?.unwrap_or(&address).to_string();
    crate::logins::mail_server_refused(engine, source, &server.host, server.port)?;
    crate::logins::mail_server_refused(engine, source, &imap_host, imap_port)?;
    smtp_check(&server, &user, password).map_err(|why| no("refused", why, "Check the address and password, or give the mail server below."))?;
    let login = format!(
        "smtp://{}:{}@{}:{}?security={}&from={}&imap={imap_port}&imap_host={imap_host}&imap_security={imap_security}",
        encoded(&user),
        encoded(password),
        server.host,
        server.port,
        server.security,
        encoded(&address)
    );
    Ok((json!({ "line": format!("{}, read at {imap_host}", server.found), "address": address, "kind": "smtp" }), login))
}

pub(super) fn check_mailbox(engine: &mut Engine<'_>, fields: &Value) -> Result<(Value, String), Value> {
    let Some((system, level)) = thread_mailbox(engine) else {
        return Err(no("no_mailbox", "No app keeps a mailbox as threads in this model.", "Install Email in Build's Apps first, then come back."));
    };
    let (mut found, login) = check_mailbox_fields(engine, &system, None, fields)?;
    found["system"] = json!(system);
    found["level"] = json!(level);
    Ok((found, login))
}

/// Turns the firm's mailbox on: its login is checked, then sealed for the mail system the thread app sends through,
/// which the outbox worker opens to read and send. It's never shown again.
pub(super) fn on_mailbox(engine: &mut Engine<'_>, actor: &Actor, body: &Value) -> Result<Value, Value> {
    let system = thread_mailbox(engine).map(|(s, _)| s).unwrap_or_default();
    if crate::sources::login_set(&system) {
        return Err(no("variable_set", format!("{} is set where Sepia runs, and it wins over a mailbox given here.", crate::sources::dsn_env(&system)), "Remove it where Sepia runs to give the mailbox here."));
    }
    if let Err(why) = sealed::Key::from_env() {
        return Err(no("no_secrets_key", why.message(), sealed::HOW_TO_SET));
    }
    let (found, login) = check_mailbox(engine, &body["fields"])?;
    crate::logins::keep_mailbox(engine, actor, &system, "typed", &found, &login)?;
    Ok(json!({ "on": "mailbox", "system": system, "line": found["line"] }))
}

pub(super) fn email_state(engine: &mut Engine<'_>) -> Value {
    let v = stored(engine, "mail");
    let cfg = mail::config(&mut engine.client);
    let system = mail_system(engine);
    let waiting: i64 = engine.client.query_one("SELECT count(*) FROM sepia.messages WHERE kind = 'reply' AND state = 'held'", &[]).map(|r| r.get(0)).unwrap_or(0);
    let pairs = cfg.as_ref().map(|c| {
        let level = system.as_ref().map(|(_, l)| l.clone()).unwrap_or_default();
        let carry = if c.compartments.is_empty() { format!("Up to {level}") } else { format!("Up to {level} · {}", c.compartments.iter().cloned().collect::<Vec<_>>().join(", ")) };
        json!([["Mailbox", v["found"]["address"].as_str().unwrap_or("Set where Sepia runs")], ["Server", v["found"]["line"].as_str().unwrap_or_default()], ["Mail may carry", carry], ["Daily digest", format!("{:02}:00 UTC", c.digest_hour)]])
    });
    let login = system.as_ref().map(|(s, _)| crate::logins::given(&mut engine.client, s));
    json!({
        "id": "email", "on": cfg.is_some(), "summary": cfg.as_ref().map(|_| v["found"]["address"].as_str().unwrap_or("On").to_string()), "pairs": pairs,
        "waiting": waiting, "given": { "password": login.flatten() }, "system": system.as_ref().map(|(s, _)| s.clone()), "level": system.map(|(_, l)| l),
    })
}

/// Turns Sepia's own mailbox off: its settings, and the login sealed for the model's mail system.
pub(super) fn clear_email(engine: &mut Engine<'_>) -> Result<(), String> {
    mail::set_config(engine, &Value::Null)?;
    if let Some((system, _)) = mail_system(engine) {
        engine.client.execute("DELETE FROM sepia.source_logins WHERE source = $1 AND connector = 'mail'", &[&system]).map_err(|_| "The mailbox couldn't be forgotten.".to_string())?;
    }
    Ok(())
}

/// Turns the firm's mailbox off: the login sealed for the thread app's mail system, and what was found.
pub(super) fn clear_mailbox(engine: &mut Engine<'_>) -> Result<(), String> {
    if let Some((system, _)) = thread_mailbox(engine) {
        engine.client.execute("DELETE FROM sepia.source_logins WHERE source = $1 AND connector = 'mail'", &[&system]).map_err(|_| "The mailbox couldn't be forgotten.".to_string())?;
    }
    engine.client.execute("DELETE FROM sepia.settings WHERE key = 'mailbox'", &[]).map_err(|_| "The mailbox couldn't be forgotten.".to_string())?;
    Ok(())
}
