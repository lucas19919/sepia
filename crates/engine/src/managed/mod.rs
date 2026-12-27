//! Managed services: the few standard systems Sepia may run itself, beside it,
//! for a firm that has none: file storage with Garage (`blob_store`), and mail and calendars with Stalwart (`mailbox`,
//! `calendar_store`). It isn't a hosting platform: each service is one opt-in Compose service in
//! `deploy/prod/docker-compose.yml`, on an internal network with no way out, that Sepia drives over its admin API with
//! an admin key only Sepia and that service hold. Sepia never has a Docker socket, so it never starts, stops or reads a
//! container: a service is started by whoever runs Sepia, with its Compose profile, and Sepia provisions inside it.
//!
//! One lifecycle serves every kind, through the [`Provisioner`] trait: `provision` (make what a capability needs, such
//! as a bucket and a key for it), `status`, `suspend` (stop Sepia using it, keeping what it holds), `resume`, `remove`,
//! and `probe` (step-by-step checks a screen shows). What a provisioner makes is a row in `sepia.managed_resources`,
//! read as a source like any other: its login is sealed in `sepia.source_logins` and its host pinned for that source, so
//! the connector reaches it in production (`crate::peers`).
//!
//! The secrets: each service's are made once by Sepia, at random, sealed under `SEPIA_SECRETS_KEY` in
//! `sepia.managed_services`, and written to the service's own key folder (`SEPIA_MANAGED_DIR/<kind>/<name>`), which only
//! Sepia and that service mount, as Garage reads its `admin_token_file`. An [`Admin`] holds the key only inside the
//! engine: it has no `Debug` that shows it, and no answer, error, log line or audit row ever holds it, or a login a
//! provisioner made.
//!
//! Who: provisioning, suspending, resuming and removing open a host to a source or change another system, so they're a
//! person's own on Sepia's screens, who may manage sources (they may manage and have Build), never an agent, Ask or an
//! AI over MCP. Reading the state is for whoever may manage sources, and every step is on the audit log.

pub mod dns;
pub mod garage;
pub mod mail;
pub mod stalwart;

use crate::Engine;
use crate::actors::Actor;
use crate::manager;
use sepia_gateway::sealed::{self, Key, Sealed};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::time::Duration;

/// Where the services' key folders are, each `<dir>/<kind>/`, when Sepia runs beside managed services.
pub const DIR_ENV: &str = "SEPIA_MANAGED_DIR";

/// A secret a provisioner holds: an admin key, or a login it made. It's never printed, formatted or logged, so it has
/// no `Display`, and its `Debug` says only that it's there.
#[derive(Clone)]
pub struct Secret(String);

impl Secret {
    pub fn new(text: impl Into<String>) -> Secret {
        Secret(text.into())
    }

    /// The secret itself, for the one place it goes: a header to its own service, or a login being sealed.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secret(…)")
    }
}

/// Why a managed step didn't work, in Sepia's own words with how to fix it. It never quotes a secret, and never quotes
/// what a service answered beyond its status code.
#[derive(Debug, Clone, PartialEq)]
pub struct Problem {
    pub code: &'static str,
    pub message: String,
    pub fix: String,
}

impl Problem {
    pub fn new(code: &'static str, message: impl Into<String>, fix: impl Into<String>) -> Problem {
        Problem { code, message: message.into(), fix: fix.into() }
    }

    pub fn json(&self) -> Value {
        json!({ "error": self.code, "message": self.message, "fix": self.fix })
    }
}

/// One step of a probe, as a screen lists it: what was checked, whether it passed, and the fix when it didn't.
#[derive(Debug, Clone, PartialEq)]
pub struct Step {
    pub step: &'static str,
    pub label: String,
    pub ok: bool,
    pub fix: Option<String>,
}

impl Step {
    pub fn passed(step: &'static str, label: impl Into<String>) -> Step {
        Step { step, label: label.into(), ok: true, fix: None }
    }

    pub fn failed(step: &'static str, label: impl Into<String>, fix: impl Into<String>) -> Step {
        Step { step, label: label.into(), ok: false, fix: Some(fix.into()) }
    }

    pub fn json(&self) -> Value {
        json!({ "step": self.step, "label": self.label, "ok": self.ok, "fix": self.fix })
    }
}

/// A login a provisioner made for the source a resource is read as, sealed as if a person had typed it in Connect.
pub struct Login {
    /// The source it's for, such as `lake` for Drive's file store.
    pub source: String,
    /// The connector that reads it, such as `lake`.
    pub connector: &'static str,
    /// How it was given, as `sepia.source_logins.how` says: a connector's preset, or `managed`.
    pub how: String,
    pub login: Secret,
    /// The service's own host and port, pinned for the source so its connector reaches it in production.
    pub pin: Option<(String, u16)>,
}

/// What `provision` made: what the service said, which is kept and shown (never a secret), and the login to seal.
pub struct Provisioned {
    pub details: Value,
    pub login: Option<Login>,
}

/// A resource as `sepia.managed_resources` keeps it, given back to its provisioner for every later step.
#[derive(Debug, Clone)]
pub struct Resource {
    pub id: i64,
    pub kind: String,
    pub name: String,
    pub capability: String,
    pub source: Option<String>,
    pub state: String,
    pub settings: Value,
    pub details: Value,
}

impl Resource {
    fn json(&self) -> Value {
        json!({
            "id": self.id,
            "kind": self.kind,
            "name": self.name,
            "capability": self.capability,
            "source": self.source,
            "state": self.state,
            "settings": self.settings,
            "details": self.details,
        })
    }
}

/// A resource's state as the service says it now: whether it answers, and what to show, such as how much is used.
pub struct Status {
    pub healthy: bool,
    pub details: Value,
}

/// One kind of managed service. A kind is one value implementing this, listed in [`provisioners`].
pub trait Provisioner: Sync {
    /// The kind, as rows and routes name it, such as `garage` or `stalwart`.
    fn kind(&self) -> &'static str;
    /// What a person reads, such as "File storage on this server".
    fn name(&self) -> &'static str;
    /// The capabilities a resource of it meets, as a pack asks for them (`blob_store`, `mailbox`, …).
    fn meets(&self) -> &'static [&'static str];
    /// Its admin API on the internal network, unless `SEPIA_MANAGED_<KIND>_URL` says otherwise, as tests do.
    fn address(&self) -> &'static str;
    /// The secrets Sepia makes for it, each written to its own file in the service's key folder. The first is the
    /// admin key [`Admin`] sends.
    fn secrets(&self) -> &'static [&'static str] {
        &["admin_token"]
    }
    /// Makes a resource for `capability` named `name`, with what the person asked for in `settings`.
    fn provision(&self, admin: &Admin, name: &str, capability: &str, settings: &Value) -> Result<Provisioned, Problem>;
    /// How the resource is now.
    fn status(&self, admin: &Admin, resource: &Resource) -> Result<Status, Problem>;
    /// Stops Sepia's own login to it working, keeping what it holds.
    fn suspend(&self, admin: &Admin, resource: &Resource) -> Result<(), Problem>;
    /// Lets Sepia's login work again after `suspend`.
    fn resume(&self, admin: &Admin, resource: &Resource) -> Result<(), Problem>;
    /// Takes the resource away in the service. What it holds is kept unless the kind says otherwise in its docs.
    fn remove(&self, admin: &Admin, resource: &Resource) -> Result<(), Problem>;
    /// Step-by-step checks for a screen. By default: the service answers and the resource is there.
    fn probe(&self, admin: &Admin, resource: &Resource) -> Vec<Step> {
        match self.status(admin, resource) {
            Ok(status) if status.healthy => vec![Step::passed("answers", "Answers"), Step::passed("ready", "Ready")],
            Ok(_) => vec![Step::passed("answers", "Answers"), Step::failed("ready", "Ready", "The service answers but isn't ready. Look at its log on the server, with docker compose logs in deploy/prod/.")],
            Err(problem) => vec![Step::failed("answers", "Answers", problem.fix)],
        }
    }
}

/// Every kind of managed service Sepia has. A new kind is a line here and its module.
pub fn provisioners() -> Vec<&'static dyn Provisioner> {
    vec![&garage::GARAGE, &stalwart::STALWART]
}

/// A kind of managed service, by its kind.
pub fn provisioner(kind: &str) -> Option<&'static dyn Provisioner> {
    provisioners().into_iter().find(|p| p.kind() == kind)
}

/// The kinds of managed service that meet a capability.
pub fn meeting(capability: &str) -> Vec<&'static dyn Provisioner> {
    provisioners().into_iter().filter(|p| p.meets().contains(&capability)).collect()
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(20))).http_status_as_error(false).max_redirects(0).build().into()
}

/// A managed service's admin API, with its key, for a provisioner to call. Only the engine makes one, and it never
/// leaves the engine.
pub struct Admin {
    pub kind: &'static str,
    pub address: String,
    key: Secret,
    /// Every secret Sepia made for the service, by name, for a provisioner that needs more than the admin key.
    secrets: serde_json::Map<String, Value>,
}

impl std::fmt::Debug for Admin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Admin({}, {}, key …)", self.kind, self.address)
    }
}

impl Admin {
    /// An admin with a key given here, for tests against a stand-in.
    pub fn with_key(kind: &'static str, address: impl Into<String>, key: Secret) -> Admin {
        Admin { kind, address: address.into().trim_end_matches('/').to_string(), key, secrets: serde_json::Map::new() }
    }

    /// One of the service's own secrets by name, such as Garage's `rpc_secret`.
    pub fn secret(&self, name: &str) -> Option<Secret> {
        self.secrets.get(name).and_then(Value::as_str).map(Secret::new)
    }

    /// Calls the admin API: `method` on `path` (starting with `/`), with a JSON body or none. A status that isn't 2xx is
    /// a problem naming only the status, never the service's body, which could echo something secret back.
    pub fn call(&self, method: &str, path: &str, body: Option<&Value>) -> Result<Value, Problem> {
        let url = format!("{}{path}", self.address);
        let bearer = format!("Bearer {}", self.key.expose());
        let agent = agent();
        let unreachable = |_| {
            Problem::new(
                "service_unreachable",
                format!("Sepia can't reach its {} at {}.", self.kind, self.address),
                "Start it on the server with docker compose up -d in deploy/prod/, and check it's on Sepia's managed network.",
            )
        };
        let response = match (method, body) {
            ("GET", _) => agent.get(&url).header("Authorization", &bearer).call(),
            ("DELETE", _) => agent.delete(&url).header("Authorization", &bearer).call(),
            ("POST", Some(b)) => agent.post(&url).header("Authorization", &bearer).header("Content-Type", "application/json").send(&b.to_string()),
            ("POST", None) => agent.post(&url).header("Authorization", &bearer).send_empty(),
            ("PUT", Some(b)) => agent.put(&url).header("Authorization", &bearer).header("Content-Type", "application/json").send(&b.to_string()),
            ("PUT", None) => agent.put(&url).header("Authorization", &bearer).send_empty(),
            _ => return Err(Problem::new("bad_call", format!("{method} isn't a call Sepia makes to a managed service."), "This is a bug in Sepia: tell whoever runs it.")),
        };
        let mut response = response.map_err(unreachable)?;
        let status = response.status().as_u16();
        let text = response.body_mut().read_to_string().unwrap_or_default();
        match status {
            200..=299 => Ok(if text.trim().is_empty() { Value::Null } else { serde_json::from_str(&text).unwrap_or(Value::Null) }),
            401 | 403 => Err(Problem::new(
                "service_refused_key",
                format!("Sepia's {} refused its admin key.", self.kind),
                format!("The service's key folder and Sepia's sealed copy differ. Restart the service so it reads {}/{}/ again.", dir_hint(), self.kind),
            )),
            404 => Err(Problem::new("service_missing", format!("Sepia's {} has no {path}.", self.kind), "Check the service's version is the one deploy/prod/docker-compose.yml names.")),
            _ => Err(Problem::new("service_failed", format!("Sepia's {} answered {status} to {method} {path}.", self.kind), "Look at its log on the server, with docker compose logs in deploy/prod/, then try again.")),
        }
    }
}

fn dir_hint() -> String {
    std::env::var(DIR_ENV).unwrap_or_else(|_| "SEPIA_MANAGED_DIR".to_string())
}

/// Where a kind's admin API is: `SEPIA_MANAGED_<KIND>_URL`, or its own address on the internal network.
pub fn address_of(provisioner: &dyn Provisioner) -> String {
    std::env::var(format!("SEPIA_MANAGED_{}_URL", provisioner.kind().to_ascii_uppercase())).ok().filter(|u| !u.trim().is_empty()).unwrap_or_else(|| provisioner.address().to_string())
}

fn what(kind: &str) -> String {
    format!("sepia managed service\u{0}{kind}")
}

fn random_hex() -> Result<String, Problem> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|_| Problem::new("no_random", "The system couldn't give Sepia random bytes.", "Try again."))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

fn secrets_of(client: &mut postgres::Client, key: &Key, kind: &str) -> Option<serde_json::Map<String, Value>> {
    let row = client.query_opt("SELECT key_id, nonce, sealed FROM sepia.managed_services WHERE kind = $1", &[&kind]).ok().flatten()?;
    let sealed = Sealed { key_id: row.get(0), nonce: row.get(1), sealed: row.get(2) };
    let plain = key.open(&what(kind), &sealed)?;
    serde_json::from_str::<Value>(&plain).ok()?.as_object().cloned()
}

/// A kind's secrets, made and sealed the first time they're asked for, with every name its provisioner lists.
fn ensure_secrets(client: &mut postgres::Client, provisioner: &dyn Provisioner) -> Result<serde_json::Map<String, Value>, Problem> {
    let key = Key::from_env().map_err(|why| Problem::new("no_secrets_key", why.message(), sealed::HOW_TO_SET))?;
    let kind = provisioner.kind();
    let mut secrets = secrets_of(client, &key, kind).unwrap_or_default();
    let missing: Vec<&str> = provisioner.secrets().iter().copied().filter(|n| !secrets.contains_key(*n)).collect();
    if missing.is_empty() {
        return Ok(secrets);
    }
    for name in missing {
        secrets.insert(name.to_string(), json!(random_hex()?));
    }
    let sealed = key.seal(&what(kind), &Value::Object(secrets.clone()).to_string()).map_err(|why| Problem::new("not_sealed", why, "Try again."))?;
    client
        .execute(
            "INSERT INTO sepia.managed_services (kind, key_id, nonce, sealed) VALUES ($1, $2, $3, $4)
             ON CONFLICT (kind) DO UPDATE SET key_id = EXCLUDED.key_id, nonce = EXCLUDED.nonce, sealed = EXCLUDED.sealed",
            &[&kind, &sealed.key_id, &sealed.nonce, &sealed.sealed],
        )
        .map_err(|_| Problem::new("not_kept", "The service's key couldn't be kept.", "Try again in a minute."))?;
    Ok(secrets)
}

/// Writes every managed service's secrets to its key folder, making them first if they aren't made, for each kind
/// whose folder `SEPIA_MANAGED_DIR` has. Sepia runs this as it starts, before the services that wait for it. A file
/// that's there already and says the same is left as it is. Says what it couldn't do, never a secret.
pub fn write_key_files(client: &mut postgres::Client) -> Vec<String> {
    let Some(dir) = std::env::var(DIR_ENV).ok().filter(|d| !d.trim().is_empty()).map(PathBuf::from) else { return Vec::new() };
    let mut said = Vec::new();
    for provisioner in provisioners() {
        let folder = dir.join(provisioner.kind());
        if !folder.is_dir() {
            continue;
        }
        match ensure_secrets(client, provisioner) {
            Ok(secrets) => {
                for (name, value) in &secrets {
                    let file = folder.join(name);
                    let text = value.as_str().unwrap_or_default();
                    if std::fs::read_to_string(&file).is_ok_and(|t| t.trim() == text) {
                        continue;
                    }
                    if write_private(&file, text).is_err() {
                        said.push(format!("Sepia couldn't write {}'s {name} in {}. Check Sepia may write there.", provisioner.kind(), folder.display()));
                    }
                }
            }
            Err(problem) => said.push(format!("{} {}", problem.message, problem.fix)),
        }
    }
    said
}

/// Writes a key file only its owner may read, as Garage asks of its secrets.
fn write_private(file: &std::path::Path, text: &str) -> std::io::Result<()> {
    std::fs::write(file, text)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(file, std::fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

/// The admin API of a kind of managed service, with its key opened from the store. Only for the engine's own use: it's
/// never returned, logged or given to a model.
pub fn admin(engine: &mut Engine<'_>, kind: &str) -> Result<(&'static dyn Provisioner, Admin), Problem> {
    let provisioner = provisioner(kind).ok_or_else(|| Problem::new("no_such_service", format!("Sepia runs no service `{kind}`."), "Use one of the kinds managed_services lists."))?;
    let secrets = ensure_secrets(&mut engine.client, provisioner)?;
    let first = provisioner.secrets().first().copied().unwrap_or("admin_token");
    let key = secrets.get(first).and_then(Value::as_str).map(Secret::new).ok_or_else(|| Problem::new("no_admin_key", "The service has no admin key.", "Restart Sepia so it makes one."))?;
    Ok((provisioner, Admin { kind: provisioner.kind(), address: address_of(provisioner).trim_end_matches('/').to_string(), key, secrets }))
}

/// The admin API of the first managed service that meets a capability, for an engine step that needs it, such as
/// Backups using storage on this server. `None` if no kind meets it.
pub fn admin_for(engine: &mut Engine<'_>, capability: &str) -> Option<Result<(&'static dyn Provisioner, Admin), Problem>> {
    let kind = meeting(capability).first()?.kind();
    Some(admin(engine, kind))
}

fn resource_from(row: &postgres::Row) -> Resource {
    Resource {
        id: row.get(0),
        kind: row.get(1),
        name: row.get(2),
        capability: row.get(3),
        source: row.get(4),
        state: row.get(5),
        settings: row.get(6),
        details: row.get(7),
    }
}

const COLUMNS: &str = "id, kind, name, capability, source, state, settings, details";

/// Every resource Sepia made, removed ones too, newest last.
pub fn resources(client: &mut postgres::Client) -> Vec<Resource> {
    client.query(&format!("SELECT {COLUMNS} FROM sepia.managed_resources ORDER BY id"), &[]).unwrap_or_default().iter().map(resource_from).collect()
}

/// The resource of a kind with this name that isn't removed, if there is one.
pub fn resource(client: &mut postgres::Client, kind: &str, name: &str) -> Option<Resource> {
    client
        .query_opt(&format!("SELECT {COLUMNS} FROM sepia.managed_resources WHERE kind = $1 AND name = $2 AND state <> 'removed' ORDER BY id DESC LIMIT 1"), &[&kind, &name])
        .ok()
        .flatten()
        .map(|r| resource_from(&r))
}

/// The resource meeting a capability that's running, if there is one: what an engine step uses, such as Backups.
pub fn running_for(client: &mut postgres::Client, capability: &str) -> Option<Resource> {
    client
        .query_opt(&format!("SELECT {COLUMNS} FROM sepia.managed_resources WHERE capability = $1 AND state = 'running' ORDER BY id DESC LIMIT 1"), &[&capability])
        .ok()
        .flatten()
        .map(|r| resource_from(&r))
}

fn no(code: &str, message: impl Into<String>, fix: impl Into<String>) -> Value {
    json!({ "error": code, "message": message.into(), "fix": fix.into() })
}

/// Whether the caller is a person signed in to Sepia's own screens, as themselves: not an agent, Ask, MCP or a token.
fn on_screens(engine: &Engine<'_>, actor: &Actor) -> bool {
    actor.kind == "person" && actor.via.is_none() && engine.through().is_none()
}

/// Checks a step that changes a managed service: a person on Sepia's screens who may manage sources. Logs it either way.
fn changing(engine: &mut Engine<'_>, actor: &Actor, step: &str, asked: &Value) -> Result<(), Value> {
    if !on_screens(engine, actor) {
        engine.log_helper(actor, step, asked, "refused");
        return Err(no(
            "signed_in_person_only",
            "Turning a service Sepia runs on or off is for a person signed in to Sepia, never an agent or an AI working for them, because it opens a host to a source.",
            "Ask the person to do it in Build's Apps, under Systems, signed in as themselves.",
        ));
    }
    manager::sourcing(engine, actor, step, asked)
}

/// What a person asked for, on the record: the kind, the name, the capability and the settings, which hold no secret.
fn asked(kind: &str, name: &str, body: &Value) -> Value {
    json!({ "kind": kind, "name": name, "capability": body["capability"], "settings": body["settings"] })
}

/// Seals a provisioner's login for its source and pins its host, as a person giving it in Connect would.
fn seal(engine: &mut Engine<'_>, actor: &Actor, login: &Login) -> Result<(), Value> {
    crate::logins::seal_login(engine, actor, &login.source, login.connector, &login.how, login.login.expose())?;
    if let Some((host, port)) = &login.pin {
        let port = i32::from(*port);
        engine
            .client
            .execute(
                "INSERT INTO sepia.private_peers (source, host, port, pinned_by) VALUES ($1, $2, $3, $4)
                 ON CONFLICT (source) DO UPDATE SET host = EXCLUDED.host, port = EXCLUDED.port, pinned_by = EXCLUDED.pinned_by, pinned_at = now()",
                &[&login.source, host, &port, &actor.id],
            )
            .map_err(|_| no("not_kept", "The service's host couldn't be pinned for its source.", "Try again in a minute."))?;
    }
    Ok(())
}

/// `POST /api/manager/managed/<kind>`: `{ "name", "capability", "settings" }` provisions a resource, or brings a
/// suspended one back, and seals the login Sepia reads it with. A person's own, on Sepia's screens.
pub fn turn_on(engine: &mut Engine<'_>, actor: &Actor, kind: &str, body: &Value) -> Value {
    let name = body["name"].as_str().unwrap_or_default().trim().to_string();
    if let Err(no) = changing(engine, actor, "managed.provision", &asked(kind, &name, body)) {
        return no;
    }
    provision(engine, actor, kind, &name, body)
}

/// Backups' own bucket in the file storage on this server, for an AI working for someone who may manage sources.
/// Only once a person has turned that storage on: it opens no host, takes no login and gives the node no space, so it's
/// not a person's own as turning storage on is.
pub(crate) fn backups_bucket(engine: &mut Engine<'_>, actor: &Actor) -> Value {
    let body = json!({ "name": "backups", "capability": "backup_store" });
    if let Err(no) = manager::sourcing(engine, actor, "managed.provision", &asked("garage", "backups", &body)) {
        return no;
    }
    if running_for(&mut engine.client, "blob_store").is_none() {
        return no("storage_off", "Storage on this server is off.", "Ask the person to turn it on in Build's Apps, under Systems, first.");
    }
    // One a person turned off stays off until a person turns it on again.
    if resource(&mut engine.client, "garage", "backups").is_some_and(|r| r.state != "running") {
        return no("turned_off", "Backups' bucket on this server was turned off by a person.", "Ask the person to turn it on again in Backups.");
    }
    provision(engine, actor, "garage", "backups", &body)
}

/// Provisions a resource, or brings a suspended one back, once who's asking has been checked.
fn provision(engine: &mut Engine<'_>, actor: &Actor, kind: &str, name: &str, body: &Value) -> Value {
    let name = name.to_string();
    if !crate::sources::is_a_plain_name(&name) {
        return no("bad_name", "A resource's name is lowercase letters, digits and underscores, starting with a letter.", "Use a name such as files or backups.");
    }
    let (provisioner, admin) = match admin(engine, kind) {
        Ok(found) => found,
        Err(problem) => return problem.json(),
    };
    let capability = body["capability"].as_str().filter(|c| !c.is_empty()).or_else(|| provisioner.meets().first().copied()).unwrap_or_default().to_string();
    if !provisioner.meets().contains(&capability.as_str()) {
        return no("bad_capability", format!("{} doesn't meet {capability}.", provisioner.name()), format!("Ask it for one of: {}.", provisioner.meets().join(", ")));
    }
    let settings = if body["settings"].is_object() { body["settings"].clone() } else { json!({}) };
    if let Some(existing) = resource(&mut engine.client, kind, &name) {
        if existing.state == "running" {
            return json!({ "ok": true, "resource": existing.json(), "already": true });
        }
        if let Err(problem) = provisioner.resume(&admin, &existing) {
            return problem.json();
        }
        let _ = engine.client.execute("UPDATE sepia.managed_resources SET state = 'running', problem = NULL, changed_by = $2, changed_at = now() WHERE id = $1", &[&existing.id, &actor.id]);
        return json!({ "ok": true, "resource": Resource { state: "running".into(), ..existing }.json() });
    }
    let made = match provisioner.provision(&admin, &name, &capability, &settings) {
        Ok(made) => made,
        Err(problem) => return problem.json(),
    };
    let source = made.login.as_ref().map(|l| l.source.clone());
    if let Some(login) = &made.login
        && let Err(no) = seal(engine, actor, login)
    {
        return no;
    }
    let row = engine.client.query_one(
        &format!(
            "INSERT INTO sepia.managed_resources (kind, name, capability, source, state, settings, details, made_by, changed_by, checked_at)
             VALUES ($1, $2, $3, $4, 'running', $5, $6, $7, $7, now()) RETURNING {COLUMNS}"
        ),
        &[&kind, &name, &capability, &source, &settings, &made.details, &actor.id],
    );
    match row {
        Ok(row) => json!({ "ok": true, "resource": resource_from(&row).json() }),
        Err(_) => no("not_kept", "The resource was made, but Sepia couldn't keep its record.", "Try again: turning it on again finds what's there."),
    }
}

/// The steps that change a resource after it's made: `suspend`, `remove`.
pub fn change(engine: &mut Engine<'_>, actor: &Actor, kind: &str, body: &Value) -> Value {
    let name = body["name"].as_str().unwrap_or_default().trim().to_string();
    let step = body["do"].as_str().unwrap_or_default();
    let tool = match step {
        "suspend" => "managed.suspend",
        "remove" => "managed.remove",
        _ => return no("bad_step", format!("`{step}` isn't a step for a managed resource."), "Send do: suspend or remove; turning it on again resumes it."),
    };
    if let Err(no) = changing(engine, actor, tool, &asked(kind, &name, body)) {
        return no;
    }
    let Some(found) = resource(&mut engine.client, kind, &name) else {
        return no("no_such_resource", format!("There's no {kind} resource `{name}`."), "Turn it on first.");
    };
    let (provisioner, admin) = match admin(engine, kind) {
        Ok(found) => found,
        Err(problem) => return problem.json(),
    };
    let (done, state) = match step {
        "suspend" => (provisioner.suspend(&admin, &found), "suspended"),
        _ => (provisioner.remove(&admin, &found), "removed"),
    };
    if let Err(problem) = done {
        return problem.json();
    }
    let _ = engine.client.execute("UPDATE sepia.managed_resources SET state = $2, changed_by = $3, changed_at = now() WHERE id = $1", &[&found.id, &state, &actor.id]);
    json!({ "ok": true, "resource": Resource { state: state.into(), ..found }.json() })
}

/// `GET /api/manager/managed`: every kind of managed service, whether Sepia can reach it, and the resources made in it
/// with how each is now. For whoever may manage sources; it names no secret.
pub fn overview(engine: &mut Engine<'_>, actor: &Actor) -> Value {
    if !manager::may_source(engine, actor) {
        engine.log_helper(actor, "managed.list", &json!({}), "refused");
        return no("not_a_data_manager", "Services Sepia runs are for whoever may manage sources and has Build.", "Ask whoever manages Sepia.");
    }
    if !engine.log_helper(actor, "managed.list", &json!({}), "ok") {
        return no("audit_failed", "This couldn't be logged, so it isn't shown.", "Tell whoever runs Sepia.");
    }
    let all = resources(&mut engine.client);
    let mut kinds = Vec::new();
    for provisioner in provisioners() {
        let mine: Vec<&Resource> = all.iter().filter(|r| r.kind == provisioner.kind() && r.state != "removed").collect();
        let mut listed = Vec::new();
        let reached = admin(engine, provisioner.kind());
        for resource in mine {
            let mut shown = resource.json();
            if let Ok((p, admin)) = &reached {
                match p.status(admin, resource) {
                    Ok(status) => {
                        shown["healthy"] = json!(status.healthy);
                        shown["now"] = status.details;
                        let _ = engine.client.execute("UPDATE sepia.managed_resources SET checked_at = now(), details = details || $2 WHERE id = $1", &[&resource.id, &shown["now"]]);
                    }
                    Err(problem) => {
                        shown["healthy"] = json!(false);
                        shown["problem"] = problem.json();
                    }
                }
            }
            listed.push(shown);
        }
        kinds.push(json!({
            "kind": provisioner.kind(),
            "name": provisioner.name(),
            "meets": provisioner.meets(),
            "reachable": reached.as_ref().map(|(p, a)| p.probe(a, &placeholder(p)).first().is_some_and(|s| s.ok)).unwrap_or(false),
            "resources": listed,
        }));
    }
    json!({ "services": kinds })
}

/// A resource that isn't made yet, for probing whether a service answers at all.
fn placeholder(provisioner: &&dyn Provisioner) -> Resource {
    Resource { id: 0, kind: provisioner.kind().into(), name: String::new(), capability: String::new(), source: None, state: "none".into(), settings: json!({}), details: json!({}) }
}

/// `POST /api/manager/managed/<kind>/probe`: `{ "name" }`, step by step, for whoever may manage sources.
pub fn probe(engine: &mut Engine<'_>, actor: &Actor, kind: &str, body: &Value) -> Value {
    let name = body["name"].as_str().unwrap_or_default().trim().to_string();
    if let Err(no) = manager::sourcing(engine, actor, "managed.probe", &json!({ "kind": kind, "name": name })) {
        return no;
    }
    let (provisioner, admin) = match admin(engine, kind) {
        Ok(found) => found,
        Err(problem) => return problem.json(),
    };
    let target = resource(&mut engine.client, kind, &name).unwrap_or_else(|| placeholder(&provisioner));
    let steps: Vec<Value> = provisioner.probe(&admin, &target).iter().map(Step::json).collect();
    json!({ "ok": steps.iter().all(|s| s["ok"] == true), "steps": steps })
}
