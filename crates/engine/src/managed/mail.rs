//! Mail on this server: what Sepia does around the Stalwart server it runs, beyond provisioning it
//! (`stalwart.rs`): the DNS records the firm sets and their live checks, how mail goes out, the firm's mailboxes, and
//! the app passwords people make for their phones and mail apps.
//!
//! - **DNS, checked live.** The records are the ones the server says the domain needs (MX, SPF, DKIM with the key it
//!   made, DMARC, autoconfig), with the server's A record and reverse DNS (PTR), and the relay's own when there is one.
//!   Each is looked up as it's checked (`dns.rs`) and is found, not yet there, or wrong, with a one-line fix naming the
//!   record. Nothing found where Sepia's record should be is ever quoted back but an address or a host's name.
//! - **How mail goes out.** Directly, or through a relay (Postmark, Amazon SES, Resend, SMTP2GO). A relay is suggested
//!   when port 25 is blocked from the server or its address has no reverse DNS yet, since a new address has no name to
//!   send from. The relay's key is typed once by a person on Sepia's screens, checked by signing in to the relay's own
//!   host, sealed in `SEPIA_KEY_MAIL_RELAY` for this use alone, and given to the mail server. It's never shown again.
//! - **Mailboxes follow people.** Once the server is on, every person in Access has a mailbox: made as they're invited,
//!   suspended at once as they're deactivated, which also takes every app password of theirs away. A shared mailbox is
//!   read by the people whose role is among its readers and who are cleared for its level, or by everyone cleared for
//!   its level when it names no role. Its threads take its level. A personal mailbox is read only by its owner, and
//!   whoever they share it with, so its threads, and a shared mailbox's that names roles, are held for those readers:
//!   above everyone to every other read, and given only by the `mailboxes` read and a thread's own read.
//! - **App passwords.** Each person makes their own in Me, for one phone or mail app: shown once, as it's made, and
//!   kept by the server only as a hash. Sepia keeps only its name. It works for IMAP, SMTP, JMAP and CalDAV.
//!
//! Who: reading where things stand and checking DNS are for whoever may manage sources, and for the AI they work with
//! over MCP or Ask. Turning the server on, choosing how mail goes out, and changing who reads a mailbox are a person's
//! own on Sepia's screens. App passwords are each person's own, on Sepia's screens. Every step is on the audit log,
//! with no key or password in it.

use super::stalwart::{self, Api, Relay};
use super::{Problem, Resource};
use crate::actors::Actor;
use crate::engine::Engine;
use crate::manager;
use crate::managed::dns::{self, Answer};
use sepia_gateway::{keys, sealed};
use serde_json::{Value, json};
use std::net::IpAddr;
use std::time::Duration;

/// The resource the firm's mail is, in `sepia.managed_resources`.
pub const RESOURCE: &str = "mail";
/// Where the relay's key is sealed, and the one use it opens for.
pub const RELAY_SLOT: &str = "SEPIA_KEY_MAIL_RELAY";
pub const RELAY_USE: &str = "mail_relay";
/// The server's address on the internet, when it isn't the A record of Sepia's own public address.
pub const PUBLIC_IP_ENV: &str = "SEPIA_MAIL_PUBLIC_IP";
/// Where port 25 is tried, to see whether the server may send mail directly: `host:port`.
pub const PORT25_ENV: &str = "SEPIA_PORT25_PROBE";
/// A relay's host for tests, in place of every relay's own. Whoever runs Sepia sets it, never a screen.
pub const RELAY_HOST_ENV: &str = "SEPIA_MAIL_RELAY_HOST";

fn no(code: &str, message: impl Into<String>, fix: impl Into<String>) -> Value {
    json!({ "error": code, "message": message.into(), "fix": fix.into() })
}

/// A person on Sepia's own screens, as themselves: not an agent, Ask, MCP or a token.
fn on_screens(engine: &Engine<'_>, actor: &Actor) -> bool {
    actor.kind == "person" && actor.via.is_none() && engine.through().is_none()
}

/// The firm's mail server, if it's been turned on.
pub fn server(client: &mut postgres::Client) -> Option<Resource> {
    super::resource(client, "stalwart", RESOURCE)
}

fn running(client: &mut postgres::Client) -> Option<Resource> {
    server(client).filter(|r| r.state == "running")
}

fn api(engine: &mut Engine<'_>) -> Result<Api, Problem> {
    let (_, admin) = super::admin(engine, "stalwart")?;
    Api::of(&admin)
}

// ---------- DNS ----------

/// One record the domain needs, and how it stands now.
#[derive(Debug, Clone, PartialEq)]
pub struct Checked {
    pub kind: String,
    pub name: String,
    pub value: String,
    pub why: Option<&'static str>,
    /// `found`, `notyet`, `wrong`, or `unknown` when DNS couldn't be asked.
    pub state: &'static str,
    pub fix: Option<String>,
}

impl Checked {
    pub fn json(&self) -> Value {
        json!({ "type": self.kind, "name": self.name, "value": self.value, "why": self.why, "state": self.state, "fix": self.fix })
    }
}

/// The server's address on the internet: `SEPIA_MAIL_PUBLIC_IP`, what the person gave, or where Sepia's own public
/// address points.
pub fn public_ip(resource: &Resource) -> Option<IpAddr> {
    if let Some(ip) = std::env::var(PUBLIC_IP_ENV).ok().and_then(|v| v.trim().parse().ok()) {
        return Some(ip);
    }
    if let Some(ip) = resource.settings["ip"].as_str().and_then(|v| v.trim().parse().ok()) {
        return Some(ip);
    }
    let public = std::env::var(crate::production::PUBLIC_URL_ENV).ok()?;
    let host = public.split("://").nth(1)?.split(['/', ':']).next()?.to_string();
    if let Ok(ip) = host.parse() {
        return Some(ip);
    }
    match dns::lookup(&host, dns::A) {
        Ok(Answer::Found(records)) => records.first().and_then(|r| r.data.parse().ok()),
        _ => None,
    }
}

/// The records the domain needs: what the server says, with its A record, reverse DNS and the relay's.
pub fn expected(api: &Api, resource: &Resource) -> Vec<(String, String, String, Option<&'static str>)> {
    let domain = resource.details["domain"].as_str().unwrap_or_default().to_string();
    let host = resource.details["host"].as_str().map(str::to_string).unwrap_or_else(|| format!("mail.{domain}"));
    let relay = resource.settings["relay"].as_str().and_then(stalwart::relay);
    let mut out: Vec<(String, String, String, Option<&'static str>)> = Vec::new();
    let ip = public_ip(resource);
    if let Some(ip) = ip {
        out.push((if ip.is_ipv4() { "A" } else { "AAAA" }.into(), host.clone(), ip.to_string(), None));
    }
    let said = api.dns_records(&domain).unwrap_or_default();
    let find = |kind: &str, name: &str, starts: &str| said.iter().find(|(k, n, v)| k == kind && n == name && v.starts_with(starts)).map(|(_, _, v)| v.clone());
    out.push(("MX".into(), domain.clone(), find("MX", &domain, "").unwrap_or_else(|| format!("10 {host}")), None));
    let mut spf = find("TXT", &domain, "v=spf1").unwrap_or_else(|| "v=spf1 mx -all".to_string());
    if let Some(relay) = relay {
        let include = format!("include:{}", relay.spf);
        if !spf.contains(&include) {
            spf = spf.replacen("v=spf1", &format!("v=spf1 {include}"), 1);
        }
    }
    out.push(("TXT".into(), domain.clone(), spf, Some("SPF")));
    let dkim_name = format!("{}._domainkey.{domain}", stalwart::DKIM_SELECTOR);
    if let Some(dkim) = said.iter().find(|(k, n, v)| k == "TXT" && *n == dkim_name && v.starts_with("v=DKIM1")).map(|(_, _, v)| v.clone()) {
        out.push(("TXT".into(), dkim_name, dkim, Some("DKIM, key made by Sepia")));
    }
    let dmarc_name = format!("_dmarc.{domain}");
    out.push(("TXT".into(), dmarc_name.clone(), find("TXT", &dmarc_name, "v=DMARC1").unwrap_or_else(|| format!("v=DMARC1; p=quarantine; rua=mailto:postmaster@{domain}")), Some("DMARC")));
    if let Some(ip) = ip {
        out.push(("PTR".into(), ip.to_string(), host.clone(), Some("Reverse DNS, set where the server is hosted")));
    }
    out.push(("CNAME".into(), format!("autoconfig.{domain}"), host.clone(), None));
    if let Some(relay) = relay {
        let (kind, name, value) = relay.record;
        out.push((kind.into(), format!("{name}.{domain}"), value.into(), Some("For the relay's bounces")));
    }
    out
}

/// Each record the domain needs, looked up now.
pub fn checked_records(api: &Api, resource: &Resource) -> Vec<Checked> {
    expected(api, resource).into_iter().map(|(kind, name, value, why)| check_one(&kind, &name, &value, why)).collect()
}

/// One record, looked up now, and what to do if it isn't right. What's found is never quoted but an address or a name.
pub fn check_one(kind: &str, name: &str, value: &str, why: Option<&'static str>) -> Checked {
    let (state, fix) = state_of(kind, name, value);
    Checked { kind: kind.to_string(), name: name.to_string(), value: value.to_string(), why, state, fix }
}

fn state_of(kind: &str, name: &str, value: &str) -> (&'static str, Option<String>) {
    let not_yet = |what: &str| ("notyet", Some(format!("Add the {what} record for {name} at your DNS host. A new record can take up to an hour to show.")));
    let ask = |n: &str, t: u16| match dns::lookup(n, t) {
        Ok(Answer::Found(r)) => Ok(r.into_iter().map(|r| r.data).collect::<Vec<_>>()),
        Ok(Answer::NoSuchName) => Ok(Vec::new()),
        Err(why) => Err(why),
    };
    let unknown = |why: String| ("unknown", Some(format!("DNS couldn't be asked about {name} ({why}). Check again in a minute.")));
    match kind {
        "A" | "AAAA" => match ask(name, if kind == "A" { dns::A } else { dns::AAAA }) {
            Err(why) => unknown(why),
            Ok(found) if found.iter().any(|f| f == value) => ("found", None),
            Ok(found) if found.is_empty() => not_yet(kind),
            Ok(found) => ("wrong", Some(format!("{name} points at {}. Set its {kind} record to {value}.", found.join(", ")))),
        },
        "MX" => match ask(name, dns::MX) {
            Err(why) => unknown(why),
            Ok(found) => {
                let host = |mx: &str| dns::plain(mx.split_whitespace().last().unwrap_or_default());
                let wanted = host(value);
                if found.iter().any(|f| host(f) == wanted) {
                    ("found", None)
                } else if found.is_empty() {
                    not_yet("MX")
                } else {
                    let others: Vec<String> = found.iter().map(|f| host(f)).collect();
                    ("wrong", Some(format!("{name}'s mail goes to {} now. Replace its MX record with {value} once you're ready to move.", others.join(", "))))
                }
            }
        },
        "CNAME" | "PTR" => {
            let t = if kind == "CNAME" { dns::CNAME } else { dns::PTR };
            let asked = if kind == "PTR" { value_ip(name).map(dns::reverse_name).unwrap_or_default() } else { name.to_string() };
            match ask(&asked, t) {
                Err(why) => unknown(why),
                Ok(found) if found.iter().any(|f| dns::plain(f) == dns::plain(value)) => ("found", None),
                Ok(found) if found.is_empty() && kind == "PTR" => ("wrong", Some(format!("{name} has no reverse DNS. Set it to {value} where the server is hosted, in its console under the server's IP."))),
                Ok(found) if found.is_empty() => not_yet(kind),
                Ok(found) => (
                    "wrong",
                    Some(if kind == "PTR" {
                        format!("{name}'s reverse DNS is {}. Set it to {value} where the server is hosted.", found.join(", "))
                    } else {
                        format!("{name} points at {}. Set it to {value}.", found.join(", "))
                    }),
                ),
            }
        }
        "TXT" => match ask(name, dns::TXT) {
            Err(why) => unknown(why),
            Ok(found) => {
                let starts = value.split([' ', ';']).next().unwrap_or_default().to_string();
                let same_kind: Vec<&String> = found.iter().filter(|f| f.trim_start().starts_with(&starts)).collect();
                if same_kind.is_empty() {
                    return not_yet("TXT");
                }
                if starts == "v=DKIM1" {
                    return if same_kind.iter().any(|f| dns::dkim_key(f) == dns::dkim_key(value)) {
                        ("found", None)
                    } else {
                        ("wrong", Some(format!("The DKIM record at {name} holds another key. Set it back to the value shown, copied as one line.")))
                    };
                }
                if starts == "v=spf1" {
                    if same_kind.len() > 1 {
                        return ("wrong", Some(format!("{name} has more than one SPF record. Keep only one, with the value shown.")));
                    }
                    let has = |part: &str| same_kind[0].split_whitespace().any(|p| p == part);
                    let needs: Vec<&str> = value.split_whitespace().filter(|p| *p == "mx" || p.starts_with("include:")).collect();
                    return if needs.iter().all(|n| has(n)) {
                        ("found", None)
                    } else {
                        ("wrong", Some(format!("The SPF record at {name} leaves out {}. Replace it with the value shown.", needs.iter().filter(|n| !has(n)).copied().collect::<Vec<_>>().join(" "))))
                    };
                }
                if same_kind.iter().any(|f| dns::squeeze(f) == dns::squeeze(value)) || starts == "v=DMARC1" {
                    ("found", None)
                } else {
                    ("wrong", Some(format!("The record at {name} holds another value. Replace it with the one shown.")))
                }
            }
        },
        _ => ("unknown", None),
    }
}

fn value_ip(text: &str) -> Option<IpAddr> {
    text.trim().parse().ok()
}

/// Whether the server may send mail out on port 25: a connection to an outside mail server opens.
pub fn port25_open() -> bool {
    let target = std::env::var(PORT25_ENV).ok().filter(|t| !t.trim().is_empty()).unwrap_or_else(|| "aspmx.l.google.com:25".to_string());
    use std::net::ToSocketAddrs;
    let Some(address) = target.to_socket_addrs().ok().and_then(|mut a| a.next()) else { return false };
    std::net::TcpStream::connect_timeout(&address, Duration::from_secs(5)).is_ok()
}

/// Whether the server's address is on Spamhaus's blocklist, if that can be said: a public resolver is refused an
/// answer, which says nothing.
pub fn blocklisted(ip: IpAddr) -> Option<bool> {
    let IpAddr::V4(v4) = ip else { return None };
    let o = v4.octets();
    match dns::lookup(&format!("{}.{}.{}.{}.zen.spamhaus.org", o[3], o[2], o[1], o[0]), dns::A) {
        Ok(Answer::NoSuchName) => Some(false),
        Ok(Answer::Found(r)) if r.is_empty() => Some(false),
        Ok(Answer::Found(r)) => (!r.iter().any(|x| x.data.starts_with("127.255.255."))).then_some(true),
        Err(_) => None,
    }
}

/// How mail should go out, as the setup suggests it: a relay when port 25 is blocked, or the address has no reverse
/// DNS yet; directly otherwise.
pub fn suggest(port25: bool, reverse_ok: bool) -> &'static str {
    if port25 && reverse_ok { "direct" } else { "relay" }
}

// ---------- Where things stand ----------

fn level_name(engine: &Engine<'_>, level: i32) -> String {
    engine.compiled.ontology.levels.get(level.max(0) as usize).cloned().unwrap_or_default()
}

/// Every mailbox Sepia keeps, as Build's Systems shows them. Never a password.
fn mailboxes_shown(engine: &mut Engine<'_>, api: Option<&Api>) -> Vec<Value> {
    let rows = engine.client.query("SELECT address, kind, owner, level, reader_roles, state, problem FROM sepia.managed_mailboxes ORDER BY kind DESC, address", &[]).unwrap_or_default();
    let mut out = Vec::new();
    for r in rows {
        let address: String = r.get(0);
        let used = api.and_then(|a| a.used(&address).ok().flatten());
        out.push(json!({
            "address": address,
            "kind": r.get::<_, String>(1),
            "owner": r.get::<_, Option<String>>(2),
            "level": level_name(engine, r.get(3)),
            "readers": r.get::<_, Vec<String>>(4),
            "state": r.get::<_, String>(5),
            "problem": r.get::<_, Option<String>>(6),
            "bytes": used,
        }));
    }
    out
}

/// Where the mail server stands, for Build's Systems and for an AI over MCP: whether it's on, the domain, how mail goes
/// out (a relay's name, never its key), the mailboxes, and what's left to set up.
pub fn status(engine: &mut Engine<'_>, actor: &Actor) -> Value {
    if let Err(no) = manager::sourcing(engine, actor, "mail.status", &json!({})) {
        return no;
    }
    let Some(resource) = server(&mut engine.client) else {
        let (levels, roles) = choices(engine);
        return json!({ "on": false, "next": "A person turns the mail server on in Build, from Email's install sheet: Sepia hosts your mail, with the firm's domain.", "relays": relays(), "levels": levels, "roles": roles });
    };
    let (levels, roles) = choices(engine);
    let reached = api(engine);
    let relay = resource.settings["relay"].as_str().and_then(stalwart::relay);
    let mailboxes = mailboxes_shown(engine, reached.as_ref().ok());
    json!({
        "on": resource.state == "running",
        "state": resource.state,
        "domain": resource.details["domain"],
        "host": resource.details["host"],
        "from": resource.details["from"],
        "sending": if relay.is_some() { "relay" } else { "direct" },
        "relay": relay.map(|r| json!({ "id": r.id, "name": r.name, "key": if keys::is_sealed(&mut engine.client, RELAY_SLOT) { "sealed" } else { "missing" } })),
        "reachable": reached.as_ref().map(|a| a.reachable().is_ok()).unwrap_or(false),
        "problem": reached.err().map(|p| p.json()),
        "mailboxes": mailboxes,
        "relays": relays(),
        "levels": levels,
        "roles": roles,
    })
}

/// The levels a shared mailbox may be at, and the roles that may read one, for the setup's choices.
fn choices(engine: &mut Engine<'_>) -> (Value, Value) {
    let roles: Vec<Value> = engine.client.query("SELECT id, name FROM sepia.roles ORDER BY name, id", &[]).unwrap_or_default().iter().map(|r| json!({ "id": r.get::<_, String>(0), "name": r.get::<_, String>(1) })).collect();
    (json!(engine.compiled.ontology.levels), json!(roles))
}

fn relays() -> Value {
    json!(stalwart::RELAYS.iter().map(|r| json!({ "id": r.id, "name": r.name, "key": if r.pair { "USER:PASSWORD" } else { "token" } })).collect::<Vec<_>>())
}

/// The DNS records the domain needs, each looked up now, with the server's reverse DNS, whether port 25 is open, the
/// blocklist, and how mail should go out. For whoever may manage sources, and their AI.
pub fn check_dns(engine: &mut Engine<'_>, actor: &Actor) -> Value {
    if let Err(no) = manager::sourcing(engine, actor, "mail.check_dns", &json!({})) {
        return no;
    }
    let Some(resource) = server(&mut engine.client) else {
        return no("mail_server_off", "The mail server isn't on, so there are no records to check yet.", "Turn it on first, with the firm's domain.");
    };
    let api = match api(engine) {
        Ok(api) => api,
        Err(p) => return p.json(),
    };
    let records = checked_records(&api, &resource);
    let found = records.iter().filter(|r| r.state == "found").count();
    let reverse_ok = records.iter().any(|r| r.kind == "PTR" && r.state == "found");
    let port25 = port25_open();
    let ip = public_ip(&resource);
    json!({
        "records": records.iter().map(Checked::json).collect::<Vec<_>>(),
        "found": found,
        "of": records.len(),
        "port25": if port25 { "open" } else { "blocked" },
        "reverse_dns": reverse_ok,
        "blocklisted": ip.and_then(blocklisted),
        "suggest": suggest(port25, reverse_ok),
        "ip_known": ip.is_some(),
    })
}

// ---------- Turning it on, and how mail goes out ----------

fn person_only(engine: &mut Engine<'_>, actor: &Actor, step: &str, recorded: &Value) -> Result<(), Value> {
    if !on_screens(engine, actor) {
        engine.log_helper(actor, step, recorded, "refused");
        return Err(no(
            "signed_in_person_only",
            "Turning the mail server on, choosing how its mail goes out and changing who reads a mailbox are for a person signed in to Sepia, never an agent or an AI working for them.",
            "Ask the person to do it in Build, signed in as themselves.",
        ));
    }
    manager::sourcing(engine, actor, step, recorded)
}

/// Turns the mail server on for the firm's domain: the domain and its DKIM key on the server, and the login Email reads
/// it with, sealed. Then every person in Access gets a mailbox. A person's own, on Sepia's screens.
pub fn turn_on(engine: &mut Engine<'_>, actor: &Actor, body: &Value) -> Value {
    let domain = body["domain"].as_str().and_then(stalwart::plain_domain);
    let recorded = json!({ "domain": domain });
    if let Err(no) = person_only(engine, actor, "mail.turn_on", &recorded) {
        return no;
    }
    let Some(domain) = domain else {
        return no("bad_domain", "That isn't a domain.", "Give the domain the firm's mail is at, such as firm.example.");
    };
    let mut settings = json!({ "domain": domain });
    if let Some(ip) = body["ip"].as_str().and_then(value_ip) {
        settings["ip"] = json!(ip.to_string());
    }
    if let Some(from) = body["from"].as_str() {
        settings["from"] = json!(from.trim().to_lowercase());
    }
    let turned = super::turn_on(engine, actor, "stalwart", &json!({ "name": RESOURCE, "capability": "mailbox", "settings": settings }));
    if turned.get("error").is_some() {
        return turned;
    }
    let made = reconcile(engine, actor);
    json!({ "ok": true, "domain": domain, "mailboxes": made })
}

/// Chooses how mail goes out: `{"relay": null}` for directly, or `{"relay": "postmark", "key": ...}`. The key is checked by
/// signing in to the relay's own host, then sealed, and never shown again. A person's own, on Sepia's screens.
pub fn set_sending(engine: &mut Engine<'_>, actor: &Actor, body: &Value) -> Value {
    let chosen = body["relay"].as_str().map(str::trim).filter(|r| !r.is_empty());
    let recorded = json!({ "relay": chosen, "key_given": body.get("key").is_some_and(|k| !k.is_null()) });
    if let Err(no) = person_only(engine, actor, "mail.sending", &recorded) {
        return no;
    }
    let Some(resource) = server(&mut engine.client) else {
        return no("mail_server_off", "The mail server isn't on.", "Turn it on first, with the firm's domain.");
    };
    let api = match api(engine) {
        Ok(api) => api,
        Err(p) => return p.json(),
    };
    let mut settings = resource.settings.clone();
    match chosen {
        None => {
            if let Err(p) = api.set_direct() {
                return p.json();
            }
            settings["relay"] = Value::Null;
        }
        Some(id) => {
            let Some(relay) = stalwart::relay(id) else {
                return no("no_such_relay", "Sepia doesn't know that relay.", "Choose Postmark, Amazon SES, Resend or SMTP2GO.");
            };
            if let Err(why) = sealed::Key::from_env() {
                return no("no_secrets_key", why.message(), sealed::HOW_TO_SET);
            }
            // A key typed now, or the one sealed before for the same relay.
            let given = body["key"].as_str().map(str::to_string);
            let key = match given.clone().or_else(|| (resource.settings["relay"].as_str() == Some(id)).then(|| keys::secret(&mut engine.client, RELAY_SLOT, RELAY_USE)).flatten()) {
                Some(key) => key,
                None => return no("missing_key", format!("{}'s key is needed once.", relay.name), format!("Paste the key from {}'s console. It's sealed, and never shown again.", relay.name)),
            };
            let (user, password) = match relay.login(&key) {
                Ok(login) => login,
                Err(why) => return no("bad_key", why, "Paste the key again, as the relay's console gives it."),
            };
            if let Err(why) = check_relay(relay, &user, &password) {
                return no("relay_refused", why, format!("Check the key in {}'s console, and that it may send mail.", relay.name));
            }
            if given.is_some()
                && let Err(why) = keys::seal(&mut engine.client, RELAY_SLOT, RELAY_USE, &key, &actor.id)
            {
                return no("not_sealed", why, sealed::HOW_TO_SET);
            }
            if let Err(p) = api.set_relay(relay, &user, &password) {
                return p.json();
            }
            settings["relay"] = json!(relay.id);
        }
    }
    let _ = engine.client.execute("UPDATE sepia.managed_resources SET settings = $2, changed_by = $3, changed_at = now() WHERE id = $1", &[&resource.id, &settings, &actor.id]);
    json!({ "ok": true, "sending": if chosen.is_some() { "relay" } else { "direct" }, "relay": chosen, "sealed": chosen.is_some() })
}

/// Signs in to the relay's own host and leaves, sending nothing.
fn check_relay(relay: &Relay, user: &str, password: &str) -> Result<(), String> {
    let (host, port, security) = match std::env::var(RELAY_HOST_ENV).ok().filter(|h| !h.trim().is_empty()) {
        Some(test) => {
            let (h, p) = test.rsplit_once(':').unwrap_or((test.as_str(), "587"));
            let local = sepia_gateway::hosts::is_local(h);
            (h.to_string(), p.parse().unwrap_or(587), if local { "none" } else { "starttls" })
        }
        None => (relay.host.to_string(), relay.port, "starttls"),
    };
    let server = crate::setups::MailServer { provider: relay.name.to_string(), host, port, security: security.to_string(), found: String::new() };
    crate::setups::smtp_check(&server, user, password).map_err(|_| format!("{} didn't take the key.", relay.name))
}

// ---------- Mailboxes ----------

/// The address a person's mailbox has: theirs, if it's at the firm's domain, else their name there.
fn address_for(person: &str, known: Option<&str>, domain: &str) -> String {
    match known.map(str::to_lowercase) {
        Some(a) if a.ends_with(&format!("@{domain}")) => a,
        _ => format!("{person}@{domain}"),
    }
}

/// Makes the mailboxes that are due and suspends the ones whose person is gone, and keeps each shared mailbox's members
/// as who may read it. Says what it did. Nothing happens while the mail server is off.
pub fn reconcile(engine: &mut Engine<'_>, by: &Actor) -> Value {
    let Some(resource) = running(&mut engine.client) else { return json!({ "off": true }) };
    let domain = resource.details["domain"].as_str().unwrap_or_default().to_string();
    let api = match api(engine) {
        Ok(api) => Some(api),
        Err(_) => None,
    };
    let people = engine
        .client
        .query(
            "SELECT a.id, a.disabled_at IS NOT NULL, m.address FROM sepia.actors a LEFT JOIN sepia.mail_people m ON m.person = a.id WHERE a.kind = 'person' ORDER BY a.id",
            &[],
        )
        .unwrap_or_default();
    let (mut made, mut suspended, mut failed) = (0, 0, 0);
    for row in people {
        let (person, disabled, known): (String, bool, Option<String>) = (row.get(0), row.get(1), row.get(2));
        let have = engine.client.query_opt("SELECT address, state FROM sepia.managed_mailboxes WHERE kind = 'personal' AND owner = $1", &[&person]).ok().flatten();
        match (have, disabled) {
            (None, false) => {
                let address = address_for(&person, known.as_deref(), &domain);
                let taken = engine.client.query_opt("SELECT 1 FROM sepia.managed_mailboxes WHERE address = $1", &[&address]).ok().flatten().is_some();
                if taken {
                    continue;
                }
                let _ = engine.client.execute("INSERT INTO sepia.managed_mailboxes (address, kind, owner, level, made_by) VALUES ($1, 'personal', $2, 0, $3)", &[&address, &person, &by.id]);
                match api.as_ref().map(|a| a.ensure_person(&address, &person)) {
                    Some(Ok(())) => {
                        let _ = engine.client.execute("UPDATE sepia.managed_mailboxes SET state = 'active', problem = NULL WHERE address = $1", &[&address]);
                        made += 1;
                    }
                    Some(Err(p)) => {
                        let _ = engine.client.execute("UPDATE sepia.managed_mailboxes SET problem = $2 WHERE address = $1", &[&address, &p.message]);
                        failed += 1;
                    }
                    None => failed += 1,
                }
            }
            (Some(r), false) => {
                let (address, state): (String, String) = (r.get(0), r.get(1));
                if state == "due" || state == "suspended" {
                    let done = api.as_ref().map(|a| a.ensure_person(&address, &person).and_then(|_| if state == "suspended" { a.resume(&address) } else { Ok(()) }));
                    if let Some(Ok(())) = done {
                        let _ = engine.client.execute("UPDATE sepia.managed_mailboxes SET state = 'active', problem = NULL, suspended_at = NULL WHERE address = $1", &[&address]);
                        made += 1;
                    }
                }
            }
            (Some(r), true) => {
                let (address, state): (String, String) = (r.get(0), r.get(1));
                if state != "suspended" {
                    if suspend(engine, api.as_ref(), &address) {
                        suspended += 1;
                    } else {
                        failed += 1;
                    }
                }
            }
            (None, true) => {}
        }
    }
    // Who reads each shared mailbox, as the server's group members.
    if let Some(api) = &api {
        let shared = engine.client.query("SELECT address FROM sepia.managed_mailboxes WHERE kind = 'shared'", &[]).unwrap_or_default();
        for row in shared {
            let address: String = row.get(0);
            let members = readers_of(engine, &address);
            match api.ensure_shared(&address, &members) {
                Ok(()) => {
                    let _ = engine.client.execute("UPDATE sepia.managed_mailboxes SET state = 'active', problem = NULL WHERE address = $1", &[&address]);
                }
                Err(p) => {
                    let _ = engine.client.execute("UPDATE sepia.managed_mailboxes SET problem = $2 WHERE address = $1", &[&address, &p.message]);
                    failed += 1;
                }
            }
        }
    }
    let said = json!({ "made": made, "suspended": suspended, "failed": failed });
    if made + suspended + failed > 0 {
        engine.log_helper(by, "mail.mailboxes", &said, if failed == 0 { "ok" } else { "partly" });
    }
    said
}

/// Suspends one person's mailbox: their app passwords stop in Sepia first, then on the server. One the server can't take
/// now is `suspend_due`, and tried again on the next round. Says whether the server took it.
fn suspend(engine: &mut Engine<'_>, api: Option<&Api>, address: &str) -> bool {
    let _ = engine.client.execute("UPDATE sepia.mail_app_passwords SET revoked_at = now(), revoked_why = 'deactivated' WHERE address = $1 AND revoked_at IS NULL", &[&address]);
    match api.map(|a| a.suspend(address)) {
        Some(Ok(())) => {
            let _ = engine.client.execute("UPDATE sepia.managed_mailboxes SET state = 'suspended', suspended_at = COALESCE(suspended_at, now()), problem = NULL WHERE address = $1", &[&address]);
            true
        }
        other => {
            let why = match other {
                Some(Err(p)) => p.message,
                _ => "The mail server couldn't be reached.".to_string(),
            };
            let _ = engine.client.execute("UPDATE sepia.managed_mailboxes SET state = 'suspend_due', problem = $2 WHERE address = $1", &[&address, &why]);
            false
        }
    }
}

/// Sepia itself, for what follows from someone else's change: a person deactivated over SCIM, or the minute's retry.
pub fn sepia() -> Actor {
    Actor { id: "sepia".to_string(), kind: "system".to_string(), works_for: None, via: None, clearance: Default::default() }
}

/// Every minute: what couldn't be done at once is tried again, such as a mailbox the server couldn't suspend.
pub fn run_once(engine: &mut Engine<'_>) {
    let due = engine.client.query_opt("SELECT 1 FROM sepia.managed_mailboxes WHERE state IN ('due', 'suspend_due') LIMIT 1", &[]).ok().flatten().is_some();
    let gone = engine
        .client
        .query_opt("SELECT 1 FROM sepia.managed_mailboxes m JOIN sepia.actors a ON a.id = m.owner WHERE m.kind = 'personal' AND a.disabled_at IS NOT NULL AND m.state <> 'suspended' LIMIT 1", &[])
        .ok()
        .flatten()
        .is_some();
    if due || gone {
        let _ = reconcile(engine, &sepia());
    }
}

/// A person was invited, deactivated or brought back: their mailbox follows at once, if the mail server is on.
pub fn person_changed(engine: &mut Engine<'_>, by: &Actor) {
    if running(&mut engine.client).is_some() {
        let _ = reconcile(engine, by);
    }
}

/// The accounts that read a shared mailbox: the personal mailboxes of the active people who may read it.
fn readers_of(engine: &mut Engine<'_>, address: &str) -> Vec<String> {
    let Some(row) = engine.client.query_opt("SELECT level, reader_roles FROM sepia.managed_mailboxes WHERE address = $1", &[&address]).ok().flatten() else { return Vec::new() };
    let (level, roles): (i32, Vec<String>) = (row.get(0), row.get(1));
    let levels = engine.compiled.ontology.levels.clone();
    engine
        .client
        .query(
            "SELECT m.address, a.level, a.role FROM sepia.managed_mailboxes m JOIN sepia.actors a ON a.id = m.owner
             WHERE m.kind = 'personal' AND m.state = 'active' AND a.disabled_at IS NULL ORDER BY m.address",
            &[],
        )
        .unwrap_or_default()
        .iter()
        .filter(|r| levels.iter().position(|l| *l == r.get::<_, String>(1)).is_some_and(|l| l as i32 >= level))
        .filter(|r| roles.is_empty() || r.get::<_, Option<String>>(2).is_some_and(|role| roles.contains(&role)))
        .map(|r| r.get(0))
        .collect()
}

/// Adds a shared mailbox, or changes who reads one: `{"address", "level", "roles"}`, at the firm's domain. An AI may add
/// a new one, which holds no mail yet; changing an existing one's readers or level is a person's own on Sepia's screens.
pub fn set_shared(engine: &mut Engine<'_>, actor: &Actor, body: &Value) -> Value {
    let address = body["address"].as_str().map(|a| a.trim().to_lowercase()).unwrap_or_default();
    let roles: Vec<String> = body["roles"].as_array().into_iter().flatten().filter_map(|r| r.as_str().map(|r| r.trim().to_string())).filter(|r| !r.is_empty()).collect();
    let level_text = body["level"].as_str().unwrap_or_default().to_string();
    let recorded = json!({ "address": address, "level": level_text, "roles": roles });
    let there = engine.client.query_opt("SELECT kind FROM sepia.managed_mailboxes WHERE address = $1", &[&address]).ok().flatten().map(|r| r.get::<_, String>(0));
    let checked = if there.is_some() { person_only(engine, actor, "mail.shared", &recorded) } else { manager::sourcing(engine, actor, "mail.shared", &recorded) };
    if let Err(no) = checked {
        return no;
    }
    let Some(resource) = server(&mut engine.client) else {
        return no("mail_server_off", "The mail server isn't on.", "Turn it on first, with the firm's domain.");
    };
    let domain = resource.details["domain"].as_str().unwrap_or_default().to_string();
    let local = address.strip_suffix(&format!("@{domain}"));
    if !local.is_some_and(|l| !l.is_empty() && l.len() <= 64 && l.chars().all(|c| c.is_ascii_alphanumeric() || ".-_+".contains(c))) {
        return no("bad_address", format!("A shared mailbox is an address at {domain}."), format!("Give one such as info@{domain}."));
    }
    if there.as_deref() == Some("personal") {
        return no("personal_mailbox", "That's a person's own mailbox.", "Choose another address for the shared one.");
    }
    let Some(level) = engine.compiled.ontology.levels.iter().position(|l| *l == level_text) else {
        return no("bad_level", "Say the mailbox's level.", format!("Use one of: {}.", engine.compiled.ontology.levels.join(", ")));
    };
    let known: Vec<String> = engine.client.query("SELECT id FROM sepia.roles", &[]).unwrap_or_default().iter().map(|r| r.get(0)).collect();
    if let Some(unknown) = roles.iter().find(|r| !known.contains(r)) {
        return no("bad_role", format!("There's no role called `{unknown}`."), "Use the roles in Settings' Access, or none for everyone cleared for its level.");
    }
    let level = level as i32;
    let kept = engine.client.execute(
        "INSERT INTO sepia.managed_mailboxes (address, kind, level, reader_roles, made_by) VALUES ($1, 'shared', $2, $3, $4)
         ON CONFLICT (address) DO UPDATE SET level = EXCLUDED.level, reader_roles = EXCLUDED.reader_roles",
        &[&address, &level, &roles, &actor.id],
    );
    if kept.is_err() {
        return no("not_kept", "The shared mailbox couldn't be kept.", "Try again in a minute.");
    }
    // Its threads take its level, and are held for its readers when it names roles.
    let held = !roles.is_empty();
    let _ = engine.client.execute(
        "UPDATE sepia.level_floors SET level = $2, held = $3 WHERE why = 'mailbox:' || $1",
        &[&address, &level, &held],
    );
    let _ = sepia_schema::apply_levels(&mut engine.client, &engine.compiled.ontology, None);
    let done = reconcile(engine, actor);
    json!({ "ok": true, "address": address, "level": level_text, "roles": roles, "mailboxes": done })
}

/// Whether a reader may open a mailbox: its owner, or someone it's shared with, for a personal one; someone with a role
/// among its readers, or anyone when it names none, for a shared one; and cleared for its level, either way. An agent
/// never opens a personal mailbox.
pub fn may_open(actor: &Actor, role: Option<&str>, kind: &str, owner: Option<&str>, level: i32, roles: &[String], shared_with: &[String]) -> bool {
    if (actor.clearance.level as i32) < level {
        return false;
    }
    match kind {
        "personal" => actor.kind == "person" && (owner == Some(actor.id.as_str()) || shared_with.contains(&actor.id)),
        "shared" => roles.is_empty() || role.is_some_and(|r| roles.iter().any(|x| x == r)),
        _ => false,
    }
}

// ---------- App passwords, in Me ----------

fn mine(engine: &mut Engine<'_>, actor: &Actor) -> Option<(String, String)> {
    engine
        .client
        .query_opt("SELECT address, state FROM sepia.managed_mailboxes WHERE kind = 'personal' AND owner = $1", &[&actor.id])
        .ok()
        .flatten()
        .map(|r| (r.get(0), r.get(1)))
}

/// Me's Mail: the person's own mailbox, the shared ones they read, and their app passwords by name. Never a password.
pub fn me(engine: &mut Engine<'_>, actor: &Actor) -> Value {
    if actor.kind != "person" {
        return no("people_only", "Mail in Me is for people.", "Sign in as a person.");
    }
    let Some(resource) = running(&mut engine.client) else { return json!({ "on": false }) };
    let host = resource.details["host"].clone();
    let own = mine(engine, actor);
    let used = match (&own, api(engine)) {
        (Some((a, _)), Ok(api)) => api.used(a).ok().flatten(),
        _ => None,
    };
    let role: Option<String> = engine.client.query_opt("SELECT role FROM sepia.actors WHERE id = $1", &[&actor.id]).ok().flatten().and_then(|r| r.get(0));
    let mut shared = Vec::new();
    for r in engine.client.query("SELECT address, kind, owner, level, reader_roles, shared_with FROM sepia.managed_mailboxes WHERE kind = 'shared' OR $1 = ANY(shared_with) ORDER BY address", &[&actor.id]).unwrap_or_default() {
        let (kind, owner, level, roles, with): (String, Option<String>, i32, Vec<String>, Vec<String>) = (r.get(1), r.get(2), r.get(3), r.get(4), r.get(5));
        if may_open(actor, role.as_deref(), &kind, owner.as_deref(), level, &roles, &with) {
            shared.push(json!({ "address": r.get::<_, String>(0), "level": level_name(engine, level) }));
        }
    }
    let passwords: Vec<Value> = engine
        .client
        .query("SELECT id, name, made_at::text FROM sepia.mail_app_passwords WHERE owner = $1 AND revoked_at IS NULL ORDER BY made_at", &[&actor.id])
        .unwrap_or_default()
        .iter()
        .map(|r| json!({ "id": r.get::<_, String>(0), "name": r.get::<_, String>(1), "made_at": r.get::<_, String>(2) }))
        .collect();
    engine.log_helper(actor, "mail.me", &json!({}), "ok");
    json!({
        "on": true,
        "mailbox": own.as_ref().map(|(a, s)| json!({ "address": a, "state": s, "bytes": used })),
        "shared": shared,
        "app_passwords": passwords,
        "settings": { "host": host, "imap": 993, "smtp": 465, "jmap": format!("https://{}/.well-known/jmap", host.as_str().unwrap_or_default()), "caldav": format!("https://{}/dav/cal", host.as_str().unwrap_or_default()) },
    })
}

/// Makes an app password for the person's own mailbox, for one phone or mail app: `{"name"}`. It's shown in this answer
/// once, and never again: the server keeps only its hash, and Sepia only its name. On Sepia's screens only.
pub fn make_app_password(engine: &mut Engine<'_>, actor: &Actor, body: &Value) -> (u16, Value) {
    let name = body["name"].as_str().map(str::trim).unwrap_or_default().chars().take(60).collect::<String>();
    let recorded = json!({ "name": name });
    if !on_screens(engine, actor) {
        engine.log_helper(actor, "mail.app_password", &recorded, "refused");
        return (403, no("signed_in_person_only", "App passwords are made in Sepia, signed in as yourself, never by an agent, an AI or a token.", "Open Me in Sepia, and add a phone there."));
    }
    let Some((address, state)) = mine(engine, actor) else {
        engine.log_helper(actor, "mail.app_password", &recorded, "refused");
        return (404, no("no_mailbox", "You have no mailbox on this server.", "Ask whoever manages Sepia to turn the mail server on, or to invite you again."));
    };
    if state != "active" {
        engine.log_helper(actor, "mail.app_password", &recorded, "refused");
        return (409, no("mailbox_suspended", "Your mailbox isn't active, so it takes no app password.", "Ask whoever manages Sepia."));
    }
    if name.is_empty() || name.chars().any(char::is_control) {
        return (400, no("bad_name", "Name the phone or mail app it's for.", "Such as Anna's iPhone."));
    }
    let made = stalwart::new_password().and_then(|p| stalwart::hash(&p).map(|h| (p, h)));
    let (password, hashed) = match made {
        Ok(m) => m,
        Err(p) => return (500, p.json()),
    };
    let id = match crate::actors::fresh_token("app") {
        Ok(t) => t.chars().filter(char::is_ascii_alphanumeric).take(16).collect::<String>(),
        Err(_) => return (500, no("failed", "No id could be made.", "Try again.")),
    };
    let api = match api(engine) {
        Ok(api) => api,
        Err(p) => return (502, p.json()),
    };
    if let Err(p) = api.add_app_password(&address, &id, &hashed) {
        engine.log_helper(actor, "mail.app_password", &recorded, "failed");
        return (502, p.json());
    }
    if engine.client.execute("INSERT INTO sepia.mail_app_passwords (id, owner, address, name) VALUES ($1, $2, $3, $4)", &[&id, &actor.id, &address, &name]).is_err() {
        let _ = api.remove_app_password(&address, &id);
        return (500, no("not_kept", "The app password couldn't be kept, so it was taken away again.", "Try again in a minute."));
    }
    engine.log_helper(actor, "mail.app_password", &json!({ "name": name, "id": id }), "ok");
    (200, json!({ "id": id, "name": name, "user": address, "password": password, "shown_once": true }))
}

/// Takes one of the person's own app passwords away. On Sepia's screens only.
pub fn revoke_app_password(engine: &mut Engine<'_>, actor: &Actor, id: &str) -> (u16, Value) {
    let recorded = json!({ "id": id });
    if !on_screens(engine, actor) {
        engine.log_helper(actor, "mail.app_password.revoke", &recorded, "refused");
        return (403, no("signed_in_person_only", "App passwords are taken away in Sepia, signed in as yourself.", "Open Me in Sepia."));
    }
    let Some(row) = engine.client.query_opt("SELECT address FROM sepia.mail_app_passwords WHERE id = $1 AND owner = $2 AND revoked_at IS NULL", &[&id, &actor.id]).ok().flatten() else {
        engine.log_helper(actor, "mail.app_password.revoke", &recorded, "not_found");
        return (404, no("not_found", "There's no such app password of yours.", "Reload Me to see the ones you have."));
    };
    let address: String = row.get(0);
    let _ = engine.client.execute("UPDATE sepia.mail_app_passwords SET revoked_at = now(), revoked_why = 'revoked' WHERE id = $1", &[&id]);
    let removed = api(engine).and_then(|a| a.remove_app_password(&address, id));
    engine.log_helper(actor, "mail.app_password.revoke", &recorded, if removed.is_ok() { "ok" } else { "failed" });
    match removed {
        Ok(()) => (200, json!({ "revoked": true })),
        Err(p) => (502, p.json()),
    }
}

/// A test of the whole setup, step by step, as the last step shows it: the server answers, every record is found, mail
/// can go out (port 25, or the relay takes its key), and every person's mailbox is there. Sends nothing.
pub fn test(engine: &mut Engine<'_>, actor: &Actor) -> Value {
    if let Err(no) = manager::sourcing(engine, actor, "mail.test", &json!({})) {
        return no;
    }
    let Some(resource) = server(&mut engine.client) else {
        return no("mail_server_off", "The mail server isn't on.", "Turn it on first.");
    };
    let mut steps = Vec::new();
    let api = api(engine);
    steps.push(json!({ "step": "answers", "ok": api.as_ref().is_ok_and(|a| a.reachable().is_ok()) }));
    let records = api.as_ref().map(|a| checked_records(a, &resource)).unwrap_or_default();
    steps.push(json!({ "step": "dns", "ok": !records.is_empty() && records.iter().all(|r| r.state == "found"), "found": records.iter().filter(|r| r.state == "found").count(), "of": records.len() }));
    let out = match resource.settings["relay"].as_str().and_then(stalwart::relay) {
        Some(relay) => keys::secret(&mut engine.client, RELAY_SLOT, RELAY_USE).and_then(|k| relay.login(&k).ok()).is_some_and(|(u, p)| check_relay(relay, &u, &p).is_ok()),
        None => port25_open(),
    };
    steps.push(json!({ "step": "sending", "ok": out }));
    let waiting: i64 = engine.client.query_one("SELECT count(*) FROM sepia.managed_mailboxes WHERE state <> 'active' AND state <> 'suspended'", &[]).map(|r| r.get(0)).unwrap_or(1);
    steps.push(json!({ "step": "mailboxes", "ok": waiting == 0 }));
    json!({ "ok": steps.iter().all(|s| s["ok"] == true), "steps": steps })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reader(id: &str, kind: &str, level: usize) -> Actor {
        Actor { id: id.to_string(), kind: kind.to_string(), works_for: None, via: None, clearance: sepia_ontology::check::Need { level, compartments: Default::default() } }
    }

    #[test]
    fn who_may_open_a_mailbox() {
        let anna = reader("anna", "person", 1);
        let roles = vec!["finance".to_string()];
        // Her own, at her level; never someone else's, and never above her.
        assert!(may_open(&anna, None, "personal", Some("anna"), 0, &[], &[]));
        assert!(!may_open(&anna, None, "personal", Some("ben"), 0, &[], &[]));
        assert!(may_open(&anna, None, "personal", Some("ben"), 0, &[], &["anna".into()]));
        assert!(!may_open(&anna, None, "personal", Some("anna"), 2, &[], &[]));
        // A shared one by role and level; one naming no role is for everyone cleared for it.
        assert!(may_open(&anna, Some("finance"), "shared", None, 1, &roles, &[]));
        assert!(!may_open(&anna, Some("sales"), "shared", None, 1, &roles, &[]));
        assert!(!may_open(&anna, Some("finance"), "shared", None, 2, &roles, &[]));
        assert!(may_open(&anna, None, "shared", None, 1, &[], &[]));
        // An agent never opens a personal mailbox.
        assert!(!may_open(&reader("bot", "agent", 3), None, "personal", Some("bot"), 0, &[], &[]));
    }

    #[test]
    fn a_relay_is_suggested_when_port_25_is_blocked_or_the_address_is_new() {
        assert_eq!(suggest(false, true), "relay");
        assert_eq!(suggest(true, false), "relay");
        assert_eq!(suggest(true, true), "direct");
        assert_eq!(address_for("anna", Some("Anna@Agentur.Example"), "agentur.example"), "anna@agentur.example");
        assert_eq!(address_for("anna", Some("anna@gmail.com"), "agentur.example"), "anna@agentur.example");
        assert_eq!(address_for("ben", None, "agentur.example"), "ben@agentur.example");
    }
}
