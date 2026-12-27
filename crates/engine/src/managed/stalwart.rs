//! Stalwart (https://stalw.art), the mail and calendar server Sepia runs for a firm that has none,
//! meeting `mailbox` and `calendar_store`: one server for both, its mail read and sent over JMAP and its calendars over
//! CalDAV. It runs as the `stalwart` Compose service in `deploy/prod/docker-compose.yml`, under the `mail` profile, on
//! the internal `managed` network, with its management API and JMAP on port 8080 there. Its own ports 25, 465, 587,
//! 993 and 443 face the internet, for mail and for people's phones and mail apps.
//!
//! Sepia calls its management API as its fallback admin, with the `admin_token` Sepia made and wrote to its key folder.
//! It reads every mailbox over JMAP as the master user `sepia-master`, with the `master_secret` it made the same way, so
//! no person's password is ever needed. What it does there, each call one request to the server's own address:
//! - **The domain and its DKIM key.** Provisioning makes the domain and a DKIM key for it on the server, by Stalwart
//!   itself, so the private half never leaves the server. Sepia reads back only the DNS records the server says the
//!   domain needs, which are public, and checks them live (`dns.rs`, `mail.rs`).
//! - **Mailboxes.** A person's own is an `individual` account at their address; a shared one is a `group` whose members
//!   are the accounts of the people who read it. A mailbox is suspended by taking away its `authenticate` permission
//!   and every app password, so no phone or mail app signs in with it any more, while mail sent to it is still kept.
//!   Resuming gives sign-in back, never the old app passwords.
//! - **App passwords.** Made by Sepia, shown once, and given to the server only as an Argon2 hash under an id of Sepia's
//!   own, so the server holds no password it could show, and Sepia keeps none at all.
//! - **How mail goes out.** Directly, or through a relay at the relay's own fixed host, with the relay's key from where
//!   it's sealed. Nothing else is ever sent there.
//!
//! Nothing the server says is passed on: a failure is said in Sepia's words with the step and the status only, since a
//! server's answer can quote what it was sent. The admin key only ever goes in a request's header.

use super::{Admin, Login, Problem, Provisioned, Provisioner, Resource, Secret, Status, Step};
use base64::Engine as _;
use serde_json::{Value, json};
use std::time::Duration;

pub struct Stalwart;

pub static STALWART: Stalwart = Stalwart;

/// Where Stalwart's JMAP and management API are on the internal network.
pub const HOST: &str = "stalwart";
pub const PORT: u16 = 8080;
/// The source the firm's mail is read as, Email's own.
pub const SOURCE: &str = "mailbox";
/// The DKIM selector Sepia makes the firm's key under.
pub const DKIM_SELECTOR: &str = "sepia2026";
/// The master user Sepia reads every mailbox as, over JMAP: `address%sepia-master`.
pub const MASTER_USER: &str = "sepia-master";
/// How Sepia's login for the firm's mail says it's this server's, in `sepia.source_logins.how`.
pub const HOW: &str = "stalwart";

/// One relay mail can go out through: its own host, what SPF includes for it, and the record it adds for bounces.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Relay {
    pub id: &'static str,
    pub name: &'static str,
    pub host: &'static str,
    pub port: u16,
    /// What the SPF record includes for it.
    pub spf: &'static str,
    /// The record it adds for bounces: its type, the name before the domain, and its value.
    pub record: (&'static str, &'static str, &'static str),
    /// Whether its key is a `user:password` pair, as SES's and SMTP2GO's SMTP logins are, rather than one token.
    pub pair: bool,
    /// The user a one-token login signs in as, if it isn't the token itself.
    pub user: Option<&'static str>,
}

/// The relays, in the order they show. Each one's host is fixed, so its key only ever goes to that relay. The
/// bounce record is the relay's default; its console says if an account has another.
pub const RELAYS: [Relay; 4] = [
    Relay { id: "postmark", name: "Postmark", host: "smtp.postmarkapp.com", port: 587, spf: "spf.mtasv.net", record: ("CNAME", "pm-bounces", "pm.mtasv.net"), pair: false, user: None },
    Relay { id: "ses", name: "Amazon SES", host: "email-smtp.eu-central-1.amazonaws.com", port: 587, spf: "amazonses.com", record: ("MX", "bounce", "10 feedback-smtp.eu-central-1.amazonses.com"), pair: true, user: None },
    Relay { id: "resend", name: "Resend", host: "smtp.resend.com", port: 587, spf: "amazonses.com", record: ("MX", "send", "10 feedback-smtp.eu-west-1.amazonses.com"), pair: false, user: Some("resend") },
    Relay { id: "smtp2go", name: "SMTP2GO", host: "mail.smtp2go.com", port: 587, spf: "spf.smtp2go.com", record: ("CNAME", "em", "return.smtp2go.net"), pair: true, user: None },
];

pub fn relay(id: &str) -> Option<&'static Relay> {
    RELAYS.iter().find(|r| r.id == id)
}

impl Relay {
    /// The SMTP user and password a key gives. A key that isn't right is said without saying it.
    pub fn login(&self, key: &str) -> Result<(String, String), String> {
        let key = key.trim();
        if key.is_empty() || key.len() > 512 || key.chars().any(char::is_control) {
            return Err(format!("{}'s key is one line of text, as its console gives it.", self.name));
        }
        if self.pair {
            let Some((user, password)) = key.split_once(':').filter(|(u, p)| !u.is_empty() && !p.is_empty()) else {
                return Err(format!("{}'s key is its SMTP user and password, written USER:PASSWORD.", self.name));
            };
            return Ok((user.to_string(), password.to_string()));
        }
        Ok((self.user.unwrap_or(key).to_string(), key.to_string()))
    }
}

/// Stalwart's management API, signed in as its fallback admin with the key in Sepia's `Admin`.
pub struct Api {
    base: String,
    authorization: String,
}

/// A body's `data`, as the management API wraps what it answers.
fn data(value: Value) -> Value {
    value.get("data").cloned().unwrap_or(value)
}

fn failed(step: &str, status: u16) -> Problem {
    Problem::new("mail_server_failed", format!("The mail server answered {status} while Sepia was {step}."), "Check the mail server is the version deploy/prod/docker-compose.yml names, then try again.")
}

impl Api {
    pub fn of(admin: &Admin) -> Result<Api, Problem> {
        let key = admin.secret("admin_token").ok_or_else(|| Problem::new("no_admin_key", "The mail server has no admin key yet.", "Restart Sepia so it makes one."))?;
        Ok(Api::with_key(&admin.address, &key))
    }

    /// The API at `base`, such as `http://stalwart:8080`, with an admin key given here, as tests give one.
    pub fn with_key(base: &str, key: &Secret) -> Api {
        let token = base64::engine::general_purpose::STANDARD.encode(format!("admin:{}", key.expose()));
        Api { base: base.trim_end_matches('/').to_string(), authorization: format!("Basic {token}") }
    }

    fn agent() -> ureq::Agent {
        ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(20))).http_status_as_error(false).max_redirects(0).proxy(None).build().into()
    }

    /// One request, and the server's status and JSON. The management API says some refusals in a 200's body, as
    /// `{"error": ...}`: one that it's already there is 409, one that it isn't 404, and any other a problem.
    fn send(&self, step: &str, method: &str, path: &str, body: Option<&Value>) -> Result<(u16, Value), Problem> {
        let url = format!("{}{path}", self.base);
        let agent = Self::agent();
        let auth = self.authorization.as_str();
        let answer = match (method, body) {
            ("GET", _) => agent.get(&url).header("Authorization", auth).call(),
            ("DELETE", _) => agent.delete(&url).header("Authorization", auth).call(),
            ("POST", Some(b)) => agent.post(&url).header("Authorization", auth).header("Content-Type", "application/json").send(&b.to_string()),
            ("PATCH", Some(b)) => agent.patch(&url).header("Authorization", auth).header("Content-Type", "application/json").send(&b.to_string()),
            _ => return Err(Problem::new("bad_call", format!("{method} isn't a call Sepia makes to the mail server."), "This is a bug in Sepia: tell whoever runs it.")),
        };
        let mut answer = answer.map_err(|_| {
            Problem::new("service_unreachable", "Sepia can't reach the mail server on its internal network.", "Start it with its profile, `docker compose --profile mail up -d` in deploy/prod/, then try again.")
        })?;
        let status = answer.status().as_u16();
        let value = serde_json::from_str::<Value>(&answer.body_mut().read_to_string().unwrap_or_default()).unwrap_or(Value::Null);
        if status == 401 || status == 403 {
            return Err(Problem::new("service_refused_key", "The mail server refused Sepia's admin key.", "Restart the mail server so it reads its key folder again."));
        }
        if status >= 500 {
            return Err(Problem::new("mail_server_failed", format!("The mail server failed ({status}) while Sepia was {step}."), "Try again in a minute. If it goes on, look at its log with `docker compose logs stalwart`."));
        }
        match value.get("error").and_then(Value::as_str) {
            Some("notFound") => Ok((404, Value::Null)),
            Some("fieldAlreadyExists" | "alreadyExists") => Ok((409, Value::Null)),
            Some(_) => Err(Problem::new("mail_server_refused", format!("The mail server refused what Sepia asked while {step}."), "Check the mail server is the version Sepia supports, then try again.")),
            None => Ok((status, value)),
        }
    }

    fn ok(&self, step: &str, method: &str, path: &str, body: Option<&Value>) -> Result<Value, Problem> {
        match self.send(step, method, path, body)? {
            (s, v) if (200..300).contains(&s) => Ok(data(v)),
            (409, _) => Ok(Value::Null),
            (s, _) => Err(failed(step, s)),
        }
    }

    /// Whether the server answers with this key.
    pub fn reachable(&self) -> Result<(), Problem> {
        self.ok("checking it answers", "GET", "/api/principal?limit=1", None).map(|_| ())
    }

    /// One account, group or domain, if the server has it.
    pub fn principal(&self, name: &str) -> Result<Option<Value>, Problem> {
        match self.send("reading a mailbox", "GET", &format!("/api/principal/{}", encode(name)), None)? {
            (404, _) => Ok(None),
            (s, v) if (200..300).contains(&s) => Ok(Some(data(v))),
            (s, _) => Err(failed("reading a mailbox", s)),
        }
    }

    fn create(&self, step: &str, principal: &Value) -> Result<(), Problem> {
        self.ok(step, "POST", "/api/principal", Some(principal)).map(|_| ())
    }

    fn patch(&self, step: &str, name: &str, changes: Value) -> Result<(), Problem> {
        self.ok(step, "PATCH", &format!("/api/principal/{}", encode(name)), Some(&changes)).map(|_| ())
    }

    /// The firm's domain, made if it isn't there.
    pub fn ensure_domain(&self, domain: &str) -> Result<(), Problem> {
        if self.principal(domain)?.is_none() {
            self.create("making the domain", &json!({ "type": "domain", "name": domain, "description": "Made by Sepia" }))?;
        }
        Ok(())
    }

    /// A DKIM key for the domain, made on the server, under Sepia's selector. Asking again keeps the one it has.
    pub fn ensure_dkim(&self, domain: &str) -> Result<(), Problem> {
        self.ok("making the DKIM key", "POST", "/api/dkim", Some(&json!({ "id": null, "algorithm": "Rsa", "domain": domain, "selector": DKIM_SELECTOR }))).map(|_| ())
    }

    /// The records the server says the domain needs, each `(type, name, value)`, names without their last dot.
    pub fn dns_records(&self, domain: &str) -> Result<Vec<(String, String, String)>, Problem> {
        let found = self.ok("reading the DNS records it needs", "GET", &format!("/api/dns/records/{}", encode(domain)), None)?;
        Ok(found
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|r| {
                let kind = r["type"].as_str()?.to_ascii_uppercase();
                let name = r["name"].as_str()?.trim_end_matches('.').to_ascii_lowercase();
                let value = r["content"].as_str()?.trim().trim_end_matches('.').to_string();
                Some((kind, name, value))
            })
            .collect())
    }

    /// A person's own mailbox, made if it isn't there, at their address, under their name.
    pub fn ensure_person(&self, address: &str, name: &str) -> Result<(), Problem> {
        if self.principal(address)?.is_none() {
            self.create("making a mailbox", &json!({ "type": "individual", "name": address, "description": name, "emails": [address], "roles": ["user"], "secrets": [] }))?;
        }
        Ok(())
    }

    /// A shared mailbox, made if it isn't there, whose members are exactly these accounts.
    pub fn ensure_shared(&self, address: &str, members: &[String]) -> Result<(), Problem> {
        match self.principal(address)? {
            None => self.create("making a shared mailbox", &json!({ "type": "group", "name": address, "description": "Shared, kept by Sepia", "emails": [address], "members": members })),
            Some(_) => self.patch("setting who reads a shared mailbox", address, json!([{ "action": "set", "field": "members", "value": members }])),
        }
    }

    /// Stops a mailbox signing in, from a phone or any mail app, and takes every app password away.
    pub fn suspend(&self, address: &str) -> Result<(), Problem> {
        let Some(found) = self.principal(address)? else { return Ok(()) };
        let mut changes = vec![json!({ "action": "addItem", "field": "disabledPermissions", "value": "authenticate" })];
        for secret in found["secrets"].as_array().into_iter().flatten().filter_map(Value::as_str) {
            if secret.starts_with("$app$") {
                changes.push(json!({ "action": "removeItem", "field": "secrets", "value": secret }));
            }
        }
        self.patch("suspending a mailbox", address, json!(changes))
    }

    /// Lets a mailbox sign in again. Its old app passwords stay gone.
    pub fn resume(&self, address: &str) -> Result<(), Problem> {
        self.patch("resuming a mailbox", address, json!([{ "action": "removeItem", "field": "disabledPermissions", "value": "authenticate" }]))
    }

    /// Gives a mailbox an app password, as its hash under Sepia's id for it.
    pub fn add_app_password(&self, address: &str, id: &str, hash: &str) -> Result<(), Problem> {
        self.patch("adding an app password", address, json!([{ "action": "addItem", "field": "secrets", "value": format!("$app${id}${hash}") }]))
    }

    /// Takes one app password away, by Sepia's id for it.
    pub fn remove_app_password(&self, address: &str, id: &str) -> Result<(), Problem> {
        let Some(found) = self.principal(address)? else { return Ok(()) };
        let prefix = format!("$app${id}$");
        let gone: Vec<Value> = found["secrets"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter(|s| s.starts_with(&prefix))
            .map(|s| json!({ "action": "removeItem", "field": "secrets", "value": s }))
            .collect();
        if gone.is_empty() {
            return Ok(());
        }
        self.patch("taking an app password away", address, json!(gone))
    }

    /// How much a mailbox holds, in bytes, if the server says.
    pub fn used(&self, address: &str) -> Result<Option<i64>, Problem> {
        Ok(self.principal(address)?.and_then(|p| p["usedQuota"].as_i64()))
    }

    fn settings(&self, step: &str, changes: Value) -> Result<(), Problem> {
        self.ok(step, "POST", "/api/settings", Some(&changes))?;
        self.ok(step, "GET", "/api/reload", None).map(|_| ())
    }

    /// Sends mail out through a relay, signed in with its SMTP login, and mail for the firm's own domain stays here.
    pub fn set_relay(&self, relay: &Relay, user: &str, password: &str) -> Result<(), Problem> {
        let port = relay.port.to_string();
        self.settings(
            "setting the relay",
            json!([
                { "type": "clear", "prefix": "remote.relay." },
                { "type": "insert", "prefix": "remote.relay", "values": [
                    ["address", relay.host], ["port", port], ["protocol", "smtp"], ["tls.implicit", "false"], ["tls.allow-invalid-certs", "false"],
                    ["auth.username", user], ["auth.secret", password]
                ], "assert_empty": false },
                { "type": "insert", "prefix": null, "values": [["queue.outbound.next-hop", "[{if = \"is_local_domain('', rcpt_domain)\", then = \"'local'\"}, {else = \"'relay'\"}]"]], "assert_empty": false },
            ]),
        )
    }

    /// Sends mail out directly, to each recipient's own server.
    pub fn set_direct(&self) -> Result<(), Problem> {
        self.settings(
            "sending directly",
            json!([
                { "type": "clear", "prefix": "remote.relay." },
                { "type": "insert", "prefix": null, "values": [["queue.outbound.next-hop", "[{if = \"is_local_domain('', rcpt_domain)\", then = \"'local'\"}, {else = false}]"]], "assert_empty": false },
            ]),
        )
    }
}

/// A name as it goes in a path.
fn encode(name: &str) -> String {
    name.bytes()
        .map(|b| match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'.' | b'-' | b'_' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// A domain the firm's mail can be at: letters, digits and hyphens in at least two parts, and nothing else.
pub fn plain_domain(text: &str) -> Option<String> {
    let d = text.trim().trim_end_matches('.').to_ascii_lowercase();
    let parts: Vec<&str> = d.split('.').collect();
    let ok = d.len() <= 200
        && parts.len() >= 2
        && parts.iter().all(|p| !p.is_empty() && p.len() <= 63 && !p.starts_with('-') && !p.ends_with('-') && p.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'));
    ok.then_some(d)
}

/// An app password, made at random: 24 letters and digits in four groups of six, easy to type on a phone.
pub fn new_password() -> Result<String, Problem> {
    const ALPHABET: &[u8] = b"abcdefghijkmnpqrstuvwxyz23456789";
    let mut bytes = [0u8; 24];
    getrandom::fill(&mut bytes).map_err(|_| Problem::new("no_random", "The system couldn't give Sepia random bytes, so nothing was made.", "Try again."))?;
    let chars: Vec<char> = bytes.iter().map(|b| ALPHABET[(*b as usize) % ALPHABET.len()] as char).collect();
    Ok(chars.chunks(6).map(|c| c.iter().collect::<String>()).collect::<Vec<_>>().join("-"))
}

/// A password's hash as the server checks it: Argon2id, in its PHC form.
pub fn hash(password: &str) -> Result<String, Problem> {
    use argon2::password_hash::{PasswordHasher, SaltString};
    let no = || Problem::new("not_hashed", "The password couldn't be hashed, so nothing was made.", "Try again.");
    let mut salt = [0u8; 16];
    getrandom::fill(&mut salt).map_err(|_| no())?;
    let salt = SaltString::encode_b64(&salt).map_err(|_| no())?;
    argon2::Argon2::default().hash_password(password.as_bytes(), &salt).map(|h| h.to_string()).map_err(|_| no())
}

/// The login Sepia reads and sends the firm's mail with: JMAP as the master user, on the internal network, from the
/// address replies go out as. Which mailboxes it reads, the worker adds as it runs (`accounts`).
fn login(admin: &Admin, from: &str) -> Result<Secret, Problem> {
    let master = admin.secret("master_secret").ok_or_else(|| Problem::new("no_master_secret", "The mail server has no master secret yet.", "Restart Sepia so it makes one."))?;
    let enc = |s: &str| encode(s);
    Ok(Secret::new(format!("jmap://{}:{}@{HOST}:{PORT}?master=1&from={}", enc(MASTER_USER), enc(master.expose()), enc(from))))
}

impl Provisioner for Stalwart {
    fn kind(&self) -> &'static str {
        "stalwart"
    }

    fn name(&self) -> &'static str {
        "Mail on this server"
    }

    fn meets(&self) -> &'static [&'static str] {
        &["mailbox", "calendar_store"]
    }

    fn address(&self) -> &'static str {
        "http://stalwart:8080"
    }

    fn secrets(&self) -> &'static [&'static str] {
        &["admin_token", "master_secret"]
    }

    /// The firm's domain and DKIM key, and, for `mailbox`, the login Email reads it with. `settings` has `domain`, and
    /// `from`, the address replies go as (`info@` the domain when not given).
    fn provision(&self, admin: &Admin, _name: &str, capability: &str, settings: &Value) -> Result<Provisioned, Problem> {
        let domain = settings["domain"].as_str().and_then(plain_domain).ok_or_else(|| Problem::new("bad_domain", "Say the firm's domain, such as firm.example.", "Give the domain the firm's mail is at."))?;
        let api = Api::of(admin)?;
        api.ensure_domain(&domain)?;
        api.ensure_dkim(&domain)?;
        let host = format!("mail.{domain}");
        let mut details = json!({ "domain": domain, "host": host, "dkim_selector": DKIM_SELECTOR });
        if capability == "calendar_store" {
            details["caldav"] = json!(format!("https://{host}/dav/cal"));
            return Ok(Provisioned { details, login: None });
        }
        let from = settings["from"].as_str().map(str::trim).filter(|f| f.ends_with(&format!("@{domain}"))).map(str::to_string).unwrap_or_else(|| format!("info@{domain}"));
        details["from"] = json!(from);
        Ok(Provisioned { details, login: Some(Login { source: SOURCE.to_string(), connector: "mail", how: HOW.to_string(), login: login(admin, &from)?, pin: Some((HOST.to_string(), PORT)) }) })
    }

    fn status(&self, admin: &Admin, resource: &Resource) -> Result<Status, Problem> {
        let api = Api::of(admin)?;
        api.reachable()?;
        let domain = resource.details["domain"].as_str().unwrap_or_default();
        let there = !domain.is_empty() && api.principal(domain)?.is_some();
        Ok(Status { healthy: there, details: json!({ "domain_there": there }) })
    }

    /// Sepia stops reading and sending through it: the worker skips a mail server that isn't running. People's own
    /// phones and mail apps keep working, and nothing it holds changes.
    fn suspend(&self, _admin: &Admin, _resource: &Resource) -> Result<(), Problem> {
        Ok(())
    }

    fn resume(&self, admin: &Admin, _resource: &Resource) -> Result<(), Problem> {
        Api::of(admin)?.reachable()
    }

    /// Sepia stops using it. Every mailbox and message stays on the server, for whoever runs Sepia to move or delete
    /// with Stalwart's own tools.
    fn remove(&self, _admin: &Admin, _resource: &Resource) -> Result<(), Problem> {
        Ok(())
    }

    fn probe(&self, admin: &Admin, resource: &Resource) -> Vec<Step> {
        let api = match Api::of(admin) {
            Ok(api) => api,
            Err(p) => return vec![Step::failed("answers", "Answers", p.fix)],
        };
        if let Err(p) = api.reachable() {
            return vec![Step::failed("answers", "Answers", p.fix)];
        }
        let mut steps = vec![Step::passed("answers", "Answers")];
        let Some(domain) = resource.details["domain"].as_str() else { return steps };
        match api.principal(domain) {
            Ok(Some(_)) => steps.push(Step::passed("domain", "Domain")),
            Ok(None) => steps.push(Step::failed("domain", "Domain", "Turn the mail server on again in Build's Apps, under Systems, so Sepia makes the domain.")),
            Err(p) => steps.push(Step::failed("domain", "Domain", p.fix)),
        }
        // The records, each checked live, as Build's Systems shows them.
        for record in super::mail::checked_records(&api, resource) {
            let label = format!("{} {}", record.kind, record.name);
            match record.fix {
                None => steps.push(Step::passed("dns", label)),
                Some(fix) => steps.push(Step::failed("dns", label, fix)),
            }
        }
        steps
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_relay_key_gives_its_login_and_never_says_it() {
        let postmark = relay("postmark").unwrap();
        assert_eq!(postmark.login("pm-token").unwrap(), ("pm-token".to_string(), "pm-token".to_string()));
        assert_eq!(relay("resend").unwrap().login("re_123").unwrap(), ("resend".to_string(), "re_123".to_string()));
        assert_eq!(relay("ses").unwrap().login("AKIA:secret").unwrap(), ("AKIA".to_string(), "secret".to_string()));
        let why = relay("ses").unwrap().login("just-one-part").unwrap_err();
        assert!(!why.contains("just-one-part"), "{why}");
        assert!(postmark.login("").is_err() && postmark.login("a\nb").is_err());
    }

    #[test]
    fn passwords_are_random_and_hashed() {
        let a = new_password().unwrap();
        assert_eq!(a.len(), 27);
        assert_ne!(a, new_password().unwrap());
        let h = hash(&a).unwrap();
        assert!(h.starts_with("$argon2id$") && !h.contains(&a));
        assert_eq!(encode("anna@firm.example"), "anna%40firm.example");
        assert_eq!(plain_domain(" Agentur.Example. "), Some("agentur.example".into()));
        assert!(plain_domain("localhost").is_none() && plain_domain("a..b").is_none() && plain_domain("x@y.z").is_none());
    }
}
